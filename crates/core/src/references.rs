//! Find Usages grouping/selection state and shared refactoring preview DTOs.
//! Protocol parsing and filesystem IO stay in the language and project modules.
use crate::{LocationLink, TextEdit, TextRange, WorkspaceEdit};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Scope switches for a rename request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct RenameOptions {
    pub search_comments_and_strings: bool,
    pub search_text_occurrences: bool,
}

/// Classification for one reference occurrence. Unknown external server
/// results fall back to [`UsageKind::Reference`].
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum UsageKind {
    Declaration,
    #[default]
    Read,
    Write,
    Import,
    TypeReference,
    Reference,
}

impl UsageKind {
    pub const ALL: [Self; 6] = [
        Self::Declaration,
        Self::Read,
        Self::Write,
        Self::Import,
        Self::TypeReference,
        Self::Reference,
    ];

    /// Stable English label used by exports and core tests. Views localize
    /// through their own locale keys.
    pub fn label(self) -> &'static str {
        match self {
            Self::Declaration => "Declaration",
            Self::Read => "Read",
            Self::Write => "Write",
            Self::Import => "Import",
            Self::TypeReference => "Type Reference",
            Self::Reference => "Reference",
        }
    }
}

/// Identity of a single occurrence for exclusion without renumbering results.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct ReferencePosition {
    pub file: PathBuf,
    pub line: u32,
    pub column: u32,
}

/// One usage row, including the code line and neighbouring context lines
/// captured by the language backend before the result reaches the UI.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReferenceUsage {
    pub file: PathBuf,
    pub range: TextRange,
    pub kind: UsageKind,
    pub line_text: String,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
}

fn byte_at_utf16(line: &str, column: u32) -> usize {
    let mut units = 0u32;
    for (index, ch) in line.char_indices() {
        if units >= column {
            return index;
        }
        units += ch.len_utf16() as u32;
    }
    line.len()
}

/// Split a line into the text before, inside and after a UTF-16 range.
pub fn highlight_parts(line: &str, start: u32, end: u32) -> (&str, &str, &str) {
    let start_byte = byte_at_utf16(line, start);
    let end_byte = byte_at_utf16(line, end).max(start_byte);
    (
        &line[..start_byte],
        &line[start_byte..end_byte],
        &line[end_byte..],
    )
}

impl ReferenceUsage {
    pub fn new(file: PathBuf, range: TextRange, kind: UsageKind, source: Option<&str>) -> Self {
        let (line_text, context_before, context_after) = match source {
            Some(source) => {
                let lines: Vec<&str> = source
                    .split('\n')
                    .map(|line| line.strip_suffix('\r').unwrap_or(line))
                    .collect();
                let line = range.start.line as usize;
                if line < lines.len() {
                    let before = lines[line.saturating_sub(2)..line]
                        .iter()
                        .map(|value| (*value).to_owned())
                        .collect();
                    let after_end = lines.len().min(line + 3);
                    let after = lines[line + 1..after_end]
                        .iter()
                        .map(|value| (*value).to_owned())
                        .collect();
                    (lines[line].to_owned(), before, after)
                } else {
                    (String::new(), Vec::new(), Vec::new())
                }
            }
            None => (String::new(), Vec::new(), Vec::new()),
        };
        Self {
            file,
            range,
            kind,
            line_text,
            context_before,
            context_after,
        }
    }

    pub fn from_link(file: PathBuf, range: TextRange, kind: UsageKind) -> Self {
        Self::new(file, range, kind, None)
    }

    pub fn from_location(link: LocationLink, kind: UsageKind) -> Self {
        Self::from_link(link.file, link.range, kind)
    }

    pub fn position(&self) -> ReferencePosition {
        ReferencePosition {
            file: self.file.clone(),
            line: self.range.start.line,
            column: self.range.start.column,
        }
    }

    /// Highlighted parts of the captured code line.
    pub fn line_parts(&self) -> (&str, &str, &str) {
        let end = if self.range.end.line == self.range.start.line {
            self.range.end.column
        } else {
            self.range.start.column
        };
        highlight_parts(&self.line_text, self.range.start.column, end)
    }

    /// Module segment shown in the grouped result tree.
    pub fn module(&self, root: &Path) -> String {
        module_name(&self.file, root)
    }
}

pub fn module_name(file: &Path, root: &Path) -> String {
    let relative = file.strip_prefix(root).unwrap_or(file);
    let mut parts = relative.components();
    match (parts.next(), parts.next()) {
        (Some(first), Some(_)) => first.as_os_str().to_string_lossy().into_owned(),
        _ => root
            .file_name()
            .or_else(|| file.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| ".".to_owned()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ReferenceViewMode {
    #[default]
    Grouped,
    Flat,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReferenceFilter {
    /// Empty means every usage kind is enabled.
    pub kinds: BTreeSet<UsageKind>,
    pub excluded_files: BTreeSet<PathBuf>,
    pub excluded_positions: BTreeSet<ReferencePosition>,
}

impl ReferenceFilter {
    pub fn accepts(&self, usage: &ReferenceUsage) -> bool {
        (self.kinds.is_empty() || self.kinds.contains(&usage.kind))
            && !self.excluded_files.contains(&usage.file)
            && !self.excluded_positions.contains(&usage.position())
    }

    pub fn visible<'a>(&self, usages: &'a [ReferenceUsage]) -> Vec<(usize, &'a ReferenceUsage)> {
        usages
            .iter()
            .enumerate()
            .filter(|(_, usage)| self.accepts(usage))
            .collect()
    }

    pub fn toggle_kind(&mut self, kind: UsageKind) {
        if !self.kinds.remove(&kind) {
            self.kinds.insert(kind);
        }
    }

    pub fn is_kind_enabled(&self, kind: UsageKind) -> bool {
        self.kinds.is_empty() || self.kinds.contains(&kind)
    }

    pub fn exclude_file(&mut self, file: PathBuf) {
        self.excluded_files.insert(file);
    }

    pub fn exclude_position(&mut self, position: ReferencePosition) {
        self.excluded_positions.insert(position);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceNodeKind {
    Module,
    File,
    UsageType,
    Usage,
}

/// A flattened visible tree row. `usage` indexes the original usage slice so
/// checkboxes survive filtering, collapsing and reruns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceTreeNode {
    pub id: String,
    pub depth: usize,
    pub kind: ReferenceNodeKind,
    pub module: Option<String>,
    pub file: Option<PathBuf>,
    pub usage_kind: Option<UsageKind>,
    pub usage: Option<usize>,
    pub count: usize,
    pub collapsed: bool,
}

fn usage_node_id(usage: &ReferenceUsage) -> String {
    format!(
        "usage:{}:{}:{}",
        usage.file.to_string_lossy(),
        usage.range.start.line,
        usage.range.start.column
    )
}

/// Build the visible `Module -> File -> Usage Type -> Usage` tree, or a flat
/// list ordered by file and position.
pub fn reference_tree(
    usages: &[ReferenceUsage],
    root: &Path,
    mode: ReferenceViewMode,
    filter: &ReferenceFilter,
    collapsed: &BTreeSet<String>,
) -> Vec<ReferenceTreeNode> {
    let mut visible = filter.visible(usages);
    visible.sort_by(|(_, a), (_, b)| {
        a.file
            .cmp(&b.file)
            .then(a.range.start.line.cmp(&b.range.start.line))
            .then(a.range.start.column.cmp(&b.range.start.column))
            .then(a.range.end.line.cmp(&b.range.end.line))
            .then(a.range.end.column.cmp(&b.range.end.column))
    });
    if mode == ReferenceViewMode::Flat {
        return visible
            .into_iter()
            .map(|(index, usage)| ReferenceTreeNode {
                id: usage_node_id(usage),
                depth: 0,
                kind: ReferenceNodeKind::Usage,
                module: None,
                file: Some(usage.file.clone()),
                usage_kind: Some(usage.kind),
                usage: Some(index),
                count: 1,
                collapsed: false,
            })
            .collect();
    }
    let mut modules: BTreeMap<String, BTreeMap<PathBuf, BTreeMap<UsageKind, Vec<usize>>>> =
        BTreeMap::new();
    for (index, usage) in visible {
        modules
            .entry(usage.module(root))
            .or_default()
            .entry(usage.file.clone())
            .or_default()
            .entry(usage.kind)
            .or_default()
            .push(index);
    }
    let mut rows = Vec::new();
    for (module, files) in modules {
        let module_count: usize = files
            .values()
            .flat_map(|kinds| kinds.values().map(Vec::len))
            .sum();
        let module_id = format!("module:{module}");
        let module_collapsed = collapsed.contains(&module_id);
        rows.push(ReferenceTreeNode {
            id: module_id,
            depth: 0,
            kind: ReferenceNodeKind::Module,
            module: Some(module.clone()),
            file: None,
            usage_kind: None,
            usage: None,
            count: module_count,
            collapsed: module_collapsed,
        });
        if module_collapsed {
            continue;
        }
        for (file, kinds) in files {
            let file_count: usize = kinds.values().map(Vec::len).sum();
            let file_id = format!("file:{}", file.to_string_lossy());
            let file_collapsed = collapsed.contains(&file_id);
            rows.push(ReferenceTreeNode {
                id: file_id,
                depth: 1,
                kind: ReferenceNodeKind::File,
                module: Some(module.clone()),
                file: Some(file.clone()),
                usage_kind: None,
                usage: None,
                count: file_count,
                collapsed: file_collapsed,
            });
            if file_collapsed {
                continue;
            }
            for kind in UsageKind::ALL {
                let Some(indices) = kinds.get(&kind) else {
                    continue;
                };
                let kind_id = format!("type:{}:{}", file.to_string_lossy(), kind.label());
                let kind_collapsed = collapsed.contains(&kind_id);
                rows.push(ReferenceTreeNode {
                    id: kind_id,
                    depth: 2,
                    kind: ReferenceNodeKind::UsageType,
                    module: Some(module.clone()),
                    file: Some(file.clone()),
                    usage_kind: Some(kind),
                    usage: None,
                    count: indices.len(),
                    collapsed: kind_collapsed,
                });
                if kind_collapsed {
                    continue;
                }
                for &index in indices {
                    let usage = &usages[index];
                    rows.push(ReferenceTreeNode {
                        id: usage_node_id(usage),
                        depth: 3,
                        kind: ReferenceNodeKind::Usage,
                        module: Some(module.clone()),
                        file: Some(file.clone()),
                        usage_kind: Some(kind),
                        usage: Some(index),
                        count: 1,
                        collapsed: false,
                    });
                }
            }
        }
    }
    rows
}

/// Every group row id, used by Collapse All and Expand All.
pub fn reference_group_ids(
    usages: &[ReferenceUsage],
    root: &Path,
    filter: &ReferenceFilter,
) -> BTreeSet<String> {
    reference_tree(
        usages,
        root,
        ReferenceViewMode::Grouped,
        filter,
        &BTreeSet::new(),
    )
    .into_iter()
    .filter(|row| row.kind != ReferenceNodeKind::Usage)
    .map(|row| row.id)
    .collect()
}

/// All visible usage indices under a group node id.
pub fn reference_group_usages(
    usages: &[ReferenceUsage],
    root: &Path,
    filter: &ReferenceFilter,
    id: &str,
) -> Vec<usize> {
    let rows = reference_tree(
        usages,
        root,
        ReferenceViewMode::Grouped,
        filter,
        &BTreeSet::new(),
    );
    let Some(start) = rows.iter().position(|row| row.id == id) else {
        return Vec::new();
    };
    let depth = rows[start].depth;
    rows[start + 1..]
        .iter()
        .take_while(|row| row.depth > depth)
        .filter_map(|row| row.usage)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Unchecked,
    Mixed,
    Checked,
}

pub fn tri_state(total: usize, selected: usize) -> CheckState {
    if selected == 0 || total == 0 {
        CheckState::Unchecked
    } else if selected >= total {
        CheckState::Checked
    } else {
        CheckState::Mixed
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReferenceSelection {
    pub selected: BTreeSet<usize>,
}

impl ReferenceSelection {
    pub fn is_selected(&self, index: usize) -> bool {
        self.selected.contains(&index)
    }

    pub fn set(&mut self, index: usize, selected: bool) {
        if selected {
            self.selected.insert(index);
        } else {
            self.selected.remove(&index);
        }
    }

    pub fn set_many(&mut self, indices: impl IntoIterator<Item = usize>, selected: bool) {
        for index in indices {
            self.set(index, selected);
        }
    }

    pub fn state(&self, indices: impl IntoIterator<Item = usize>) -> CheckState {
        let mut total = 0usize;
        let mut selected = 0usize;
        for index in indices {
            total += 1;
            if self.selected.contains(&index) {
                selected += 1;
            }
        }
        tri_state(total, selected)
    }

    pub fn retain(&mut self, indices: &BTreeSet<usize>) {
        self.selected.retain(|index| indices.contains(index));
    }
}

/// Plain-text export of the visible usages, independent of UI rendering.
pub fn export_references(
    usages: &[ReferenceUsage],
    root: &Path,
    filter: &ReferenceFilter,
) -> String {
    let mut visible = filter.visible(usages);
    visible.sort_by(|(_, a), (_, b)| {
        a.module(root)
            .cmp(&b.module(root))
            .then(a.file.cmp(&b.file))
            .then(a.range.start.line.cmp(&b.range.start.line))
            .then(a.range.start.column.cmp(&b.range.start.column))
    });
    let mut output = String::new();
    for (_, usage) in visible {
        let path = usage
            .file
            .strip_prefix(root)
            .unwrap_or(&usage.file)
            .to_string_lossy()
            .replace('\\', "/");
        output.push_str(&format!(
            "{}:{}:{} [{}] {}\n",
            path,
            usage.range.start.line.saturating_add(1),
            usage.range.start.column.saturating_add(1),
            usage.kind.label(),
            usage.line_text.trim()
        ));
    }
    output
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RefactorConflictKind {
    ReadOnlyFile,
    DuplicateName,
    BreaksExport,
    StaleFile,
    InvalidEdit,
}

impl RefactorConflictKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnlyFile => "read-only",
            Self::DuplicateName => "duplicate-name",
            Self::BreaksExport => "breaks-export",
            Self::StaleFile => "stale",
            Self::InvalidEdit => "invalid-edit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RefactorConflict {
    pub kind: RefactorConflictKind,
    pub file: Option<PathBuf>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefactorFilePreview {
    pub path: PathBuf,
    pub edits: Vec<TextEdit>,
    pub before: String,
    pub after: String,
    pub conflict: Option<RefactorConflict>,
}

impl RefactorFilePreview {
    pub fn is_conflicted(&self) -> bool {
        self.conflict.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefactorPreview {
    pub title: String,
    pub old_name: String,
    pub new_name: String,
    pub files: Vec<RefactorFilePreview>,
    pub conflicts: Vec<RefactorConflict>,
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '$')
}

fn declares_name(text: &str, name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "function ",
        "class ",
        "interface ",
        "enum ",
        "namespace ",
        "module ",
        "type ",
        "struct ",
        "const ",
        "let ",
        "var ",
    ];
    text.lines().any(|line| {
        let mut trimmed = line.trim_start();
        for modifier in [
            "export ", "default ", "async ", "public ", "private ", "static ",
        ] {
            if let Some(rest) = trimmed.strip_prefix(modifier) {
                trimmed = rest.trim_start();
            }
        }
        PREFIXES.iter().any(|prefix| {
            trimmed.strip_prefix(prefix).is_some_and(|rest| {
                let rest = rest.trim_start();
                rest.strip_prefix(name)
                    .is_some_and(|tail| tail.chars().next().is_none_or(|ch| !is_ident_char(ch)))
            })
        })
    })
}

fn export_removed(before: &str, after: &str) -> bool {
    before.trim() != after.trim()
        && before
            .lines()
            .any(|line| line.trim_start().starts_with("export "))
        && !after
            .lines()
            .any(|line| line.trim_start().starts_with("export "))
}

fn preview_file(
    path: PathBuf,
    edits: Vec<TextEdit>,
    before: String,
    after: String,
    conflict: Option<RefactorConflict>,
) -> Option<RefactorFilePreview> {
    if after == before && conflict.is_none() {
        return None;
    }
    Some(RefactorFilePreview {
        path,
        edits,
        before,
        after,
        conflict,
    })
}

fn read_only_conflict(path: &Path, read_only: &dyn Fn(&Path) -> bool) -> Option<RefactorConflict> {
    read_only(path).then(|| RefactorConflict {
        kind: RefactorConflictKind::ReadOnlyFile,
        file: Some(path.to_owned()),
        detail: "File is read-only".into(),
    })
}

/// Build per-file before/after previews from a workspace edit and a source map.
/// Invalid or missing sources are reported as per-file conflicts so the rest
/// of a multi-file refactoring can still be reviewed and applied.
pub fn build_refactor_preview(
    title: &str,
    old_name: &str,
    new_name: &str,
    edit: &WorkspaceEdit,
    sources: &BTreeMap<PathBuf, String>,
    read_only: &dyn Fn(&Path) -> bool,
) -> RefactorPreview {
    let mut grouped: BTreeMap<PathBuf, Vec<TextEdit>> = BTreeMap::new();
    for file in &edit.file_edits {
        if file.edits.is_empty() {
            continue;
        }
        grouped
            .entry(file.file.clone())
            .or_default()
            .extend(file.edits.iter().cloned());
    }
    let mut conflicts: Vec<RefactorConflict> = Vec::new();
    let mut duplicate_targets: BTreeSet<PathBuf> = BTreeSet::new();
    if !new_name.is_empty() && new_name != old_name {
        for (path, text) in sources {
            let declares = declares_name(text, new_name);
            // The edited source may already reference the new name. Only keep
            // declarations that are not inside edited files below.
            if declares {
                duplicate_targets.insert(path.clone());
            }
        }
    }
    let mut files: Vec<RefactorFilePreview> = Vec::new();
    for (path, mut edits) in grouped {
        edits.sort_by_key(|edit| (edit.range.start.line, edit.range.start.column));
        let before = sources.get(&path).cloned().unwrap_or_default();
        let mut conflict = None;
        if !sources.contains_key(&path) {
            conflict = Some(RefactorConflict {
                kind: RefactorConflictKind::StaleFile,
                file: Some(path.clone()),
                detail: "Source file is not available".into(),
            });
        } else if let Some(read_only) = read_only_conflict(&path, read_only) {
            conflict = Some(read_only);
        }
        let after = match TextEdit::apply_all(&before, &edits) {
            Ok(after) => after,
            Err(error) => {
                conflict = Some(RefactorConflict {
                    kind: RefactorConflictKind::InvalidEdit,
                    file: Some(path.clone()),
                    detail: error.to_string(),
                });
                before.clone()
            }
        };
        if conflict.is_none() && export_removed(&before, &after) {
            conflict = Some(RefactorConflict {
                kind: RefactorConflictKind::BreaksExport,
                file: Some(path.clone()),
                detail: "Change removes an exported declaration".into(),
            });
        }
        if conflict.is_none() && duplicate_targets.contains(&path) && old_name != new_name {
            conflict = Some(RefactorConflict {
                kind: RefactorConflictKind::DuplicateName,
                file: Some(path.clone()),
                detail: format!("Name '{new_name}' is already declared in this file"),
            });
        }
        if let Some(conflict) = &conflict
            && conflicts.last() != Some(conflict)
        {
            conflicts.push(conflict.clone());
        }
        if let Some(file) = preview_file(path, edits, before, after, conflict) {
            files.push(file);
        }
    }
    if old_name != new_name {
        let previewed: BTreeSet<PathBuf> = files.iter().map(|f| f.path.clone()).collect();
        for path in duplicate_targets.difference(&previewed) {
            let conflict = RefactorConflict {
                kind: RefactorConflictKind::DuplicateName,
                file: Some(path.clone()),
                detail: format!("Name '{new_name}' is already declared in this file"),
            };
            if !conflicts.contains(&conflict) {
                conflicts.push(conflict);
            }
        }
    }
    RefactorPreview {
        title: title.to_owned(),
        old_name: old_name.to_owned(),
        new_name: new_name.to_owned(),
        files,
        conflicts,
    }
}

/// Build a preview for a source refactoring plan. Each changed file is one
/// selectable change; moving or renaming files stays applied with the plan.
pub fn build_source_plan_preview(
    title: &str,
    plan: &crate::source::SourcePlan,
    read_only: &dyn Fn(&Path) -> bool,
) -> RefactorPreview {
    let mut files: Vec<RefactorFilePreview> = Vec::new();
    let mut conflicts: Vec<RefactorConflict> = Vec::new();
    for change in &plan.changes {
        let before = change.before.clone().unwrap_or_default();
        let after = change.after.clone();
        let mut conflict = read_only_conflict(&change.path, read_only);
        if conflict.is_none() && export_removed(&before, &after) {
            conflict = Some(RefactorConflict {
                kind: RefactorConflictKind::BreaksExport,
                file: Some(change.path.clone()),
                detail: "Change removes an exported declaration".into(),
            });
        }
        if let Some(conflict) = &conflict {
            conflicts.push(conflict.clone());
        }
        if let Some(file) = preview_file(change.path.clone(), Vec::new(), before, after, conflict) {
            files.push(file);
        }
    }
    let rename = plan.rename.as_ref().and_then(|(from, to)| {
        let from_name = from.file_name()?.to_string_lossy().into_owned();
        let to_name = to.file_name()?.to_string_lossy().into_owned();
        Some((from_name, to_name))
    });
    let (old_name, new_name) = rename.unwrap_or_default();
    RefactorPreview {
        title: title.to_owned(),
        old_name,
        new_name,
        files,
        conflicts,
    }
}

/// Filter a workspace edit to the selected files while preserving snapshot
/// validation data for plugin edits.
pub fn selected_workspace_edit(
    edit: &WorkspaceEdit,
    selected: &BTreeSet<PathBuf>,
) -> WorkspaceEdit {
    WorkspaceEdit {
        file_edits: edit
            .file_edits
            .iter()
            .filter(|file| selected.contains(&file.file))
            .cloned()
            .collect(),
        snapshot: edit.snapshot.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FileEdit, TextPosition, TextRange};

    fn pos(line: u32, column: u32) -> TextPosition {
        TextPosition { line, column }
    }
    fn range(line: u32, start: u32, end: u32) -> TextRange {
        TextRange {
            start: pos(line, start),
            end: pos(line, end),
        }
    }
    fn usage(path: &str, line: u32, col: u32, kind: UsageKind, text: &str) -> ReferenceUsage {
        ReferenceUsage::new(
            PathBuf::from(path),
            range(line, col, col + 4),
            kind,
            Some(text),
        )
    }

    #[test]
    fn usages_capture_code_context_and_unicode_highlight_parts() {
        let source = "line0\n  const greet = 1;\nline2\nline3";
        let usage = ReferenceUsage::new(
            "src/a.ets".into(),
            range(1, 8, 13),
            UsageKind::Declaration,
            Some(source),
        );
        assert_eq!(usage.line_text, "  const greet = 1;");
        assert_eq!(usage.context_before, ["line0"]);
        assert_eq!(usage.context_after, ["line2", "line3"]);
        assert_eq!(usage.line_parts(), ("  const ", "greet", " = 1;"));
        assert_eq!(highlight_parts("'📚' greet", 5, 10), ("'📚' ", "greet", ""));
    }

    #[test]
    fn grouping_orders_modules_files_types_and_respects_filters_and_collapse() {
        let root = Path::new("/work/demo");
        let usages = vec![
            usage("/work/demo/feature/A.ets", 2, 4, UsageKind::Write, "a"),
            usage("/work/demo/entry/Index.ets", 0, 1, UsageKind::Import, "b"),
            usage("/work/demo/entry/Index.ets", 5, 2, UsageKind::Read, "c"),
            usage(
                "/work/demo/feature/A.ets",
                0,
                0,
                UsageKind::Declaration,
                "d",
            ),
        ];
        let filter = ReferenceFilter::default();
        let tree = reference_tree(
            &usages,
            root,
            ReferenceViewMode::Grouped,
            &filter,
            &BTreeSet::new(),
        );
        let labels: Vec<_> = tree
            .iter()
            .map(|node| {
                (
                    node.depth,
                    node.kind,
                    node.module.clone(),
                    node.usage_kind,
                    node.count,
                )
            })
            .collect();
        assert_eq!(
            labels[0],
            (
                0,
                ReferenceNodeKind::Module,
                Some(String::from("entry")),
                None,
                2
            )
        );
        assert_eq!(labels[1].1, ReferenceNodeKind::File);
        assert_eq!(labels[1].4, 2);
        assert_eq!(labels[2].1, ReferenceNodeKind::UsageType);
        assert_eq!(labels[2].3, Some(UsageKind::Read));
        assert_eq!(labels[3].1, ReferenceNodeKind::Usage);
        assert_eq!(labels[4].3, Some(UsageKind::Import));

        // Exclude one file and verify the module count shrinks.
        let mut filter = filter;
        filter
            .excluded_files
            .insert(PathBuf::from("/work/demo/entry/Index.ets"));
        let tree = reference_tree(
            &usages,
            root,
            ReferenceViewMode::Grouped,
            &filter,
            &BTreeSet::new(),
        );
        assert!(
            tree.iter()
                .all(|node| node.file.as_deref() != Some(Path::new("/work/demo/entry/Index.ets")))
        );
        assert_eq!(
            tree.iter()
                .find(|node| node.kind == ReferenceNodeKind::Module)
                .unwrap()
                .count,
            2
        );

        // Collapsing the file hides its type and usage rows.
        let file_id = "file:/work/demo/feature/A.ets".to_owned();
        let mut collapsed = BTreeSet::new();
        collapsed.insert(file_id.clone());
        let tree = reference_tree(
            &usages,
            root,
            ReferenceViewMode::Grouped,
            &ReferenceFilter::default(),
            &collapsed,
        );
        assert!(tree.iter().any(|node| node.id == file_id && node.collapsed));
        assert!(
            !tree
                .iter()
                .any(|node| node.kind == ReferenceNodeKind::UsageType
                    && node.file.as_deref() == Some(Path::new("/work/demo/feature/A.ets")))
        );

        let flat = reference_tree(
            &usages,
            root,
            ReferenceViewMode::Flat,
            &ReferenceFilter::default(),
            &BTreeSet::new(),
        );
        assert_eq!(flat.len(), 4);
        assert!(
            flat.iter()
                .all(|node| node.depth == 0 && node.kind == ReferenceNodeKind::Usage)
        );
        assert_eq!(
            reference_group_usages(&usages, root, &ReferenceFilter::default(), &file_id).len(),
            2
        );
    }

    #[test]
    fn selection_tracks_tri_state_and_exports_visible_rows() {
        let mut selection = ReferenceSelection::default();
        assert_eq!(selection.state([0, 1, 2]), CheckState::Unchecked);
        selection.set_many([0, 1], true);
        assert_eq!(selection.state([0, 1, 2]), CheckState::Mixed);
        selection.set(2, true);
        assert_eq!(selection.state([0, 1, 2]), CheckState::Checked);
        selection.set_many([0, 1, 2], false);
        assert_eq!(selection.state([0, 1, 2]), CheckState::Unchecked);
        assert_eq!(tri_state(0, 0), CheckState::Unchecked);

        let root = Path::new("/work");
        let usages = vec![
            usage("/work/entry/A.ets", 0, 2, UsageKind::Read, "  greet();"),
            usage("/work/entry/A.ets", 1, 0, UsageKind::Write, "  greet = 1;"),
        ];
        let mut filter = ReferenceFilter::default();
        filter.toggle_kind(UsageKind::Read);
        let exported = export_references(&usages, root, &filter);
        assert_eq!(exported, "entry/A.ets:1:3 [Read] greet();\n");
    }

    #[test]
    fn refactor_preview_reports_conflicts_and_filters_selected_files() {
        let edit = WorkspaceEdit {
            file_edits: ["a.ets", "b.ets", "c.ets"]
                .into_iter()
                .map(|name| FileEdit {
                    file: PathBuf::from(name),
                    edits: vec![TextEdit {
                        range: range(0, 0, 5),
                        new_text: "world".into(),
                    }],
                })
                .collect(),
            snapshot: None,
        };
        let sources = BTreeMap::from([
            (PathBuf::from("a.ets"), "hello()".to_owned()),
            (PathBuf::from("b.ets"), "hello()".to_owned()),
            (PathBuf::from("c.ets"), "hello()".to_owned()),
        ]);
        let read_only = |path: &Path| path == Path::new("b.ets");
        let preview =
            build_refactor_preview("Rename", "hello", "world", &edit, &sources, &read_only);
        assert_eq!(preview.files.len(), 3);
        assert!(
            preview
                .files
                .iter()
                .find(|f| f.path == Path::new("b.ets"))
                .unwrap()
                .is_conflicted()
        );
        assert_eq!(
            preview.conflicts[0].kind,
            RefactorConflictKind::ReadOnlyFile
        );
        assert_eq!(
            preview
                .files
                .iter()
                .find(|f| f.path == Path::new("a.ets"))
                .unwrap()
                .after,
            "world()"
        );
        let selected: BTreeSet<_> = [PathBuf::from("a.ets"), PathBuf::from("c.ets")]
            .into_iter()
            .collect();
        let filtered = selected_workspace_edit(&edit, &selected);
        assert_eq!(filtered.file_edits.len(), 2);
        assert!(
            filtered
                .file_edits
                .iter()
                .all(|f| selected.contains(&f.file))
        );
    }

    #[test]
    fn refactor_preview_detects_duplicate_declarations_and_export_loss() {
        let edit = WorkspaceEdit {
            file_edits: vec![FileEdit {
                file: "a.ets".into(),
                edits: vec![TextEdit {
                    range: range(0, 7, 12),
                    new_text: "world".into(),
                }],
            }],
            snapshot: None,
        };
        let sources = BTreeMap::from([
            (
                PathBuf::from("a.ets"),
                "export function hello() {}".to_owned(),
            ),
            (PathBuf::from("b.ets"), "export class world {}".to_owned()),
        ]);
        let read_only = |_: &Path| false;
        let preview =
            build_refactor_preview("Rename", "hello", "world", &edit, &sources, &read_only);
        assert!(
            preview
                .conflicts
                .iter()
                .any(|c| c.kind == RefactorConflictKind::DuplicateName
                    && c.file == Some(PathBuf::from("b.ets")))
        );
        assert!(
            !preview
                .conflicts
                .iter()
                .any(|c| c.kind == RefactorConflictKind::BreaksExport)
        );
        let plan = crate::source::SourcePlan {
            changes: vec![crate::source::SourceChange {
                path: PathBuf::from("a.ets"),
                before: Some("export function hello() {}".into()),
                after: String::new(),
            }],
            ..Default::default()
        };
        let preview = build_source_plan_preview("Delete", &plan, &read_only);
        assert!(
            preview
                .conflicts
                .iter()
                .any(|c| c.kind == RefactorConflictKind::BreaksExport)
        );
    }
}
