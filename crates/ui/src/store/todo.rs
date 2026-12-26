//! Per-project TODO index. Serialize incremental scans so saves made while a
//! scan is in flight are replayed against its result, including deletions.
use crate::{plugins::background_task, services::app_services};
use nsh_core::prelude::*;
use open_deveco_core::{
    TodoMatch, TodoPattern,
    model::{TodoFilter, TodoRule, TodoRules},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    rc::Rc,
};

fn cmp_match(a: &TodoMatch, b: &TodoMatch) -> std::cmp::Ordering {
    a.path
        .cmp(&b.path)
        .then(a.line.cmp(&b.line))
        .then(a.column.cmp(&b.column))
}

#[derive(Clone, Default)]
pub(crate) struct Index {
    pub root: Option<PathBuf>,
    pub patterns: Option<Vec<TodoPattern>>,
    pub selected: Option<TodoPattern>,
    pub selected_filter: Option<TodoFilter>,
    pub rules: Option<TodoRules>,
    pub items: Rc<Vec<TodoMatch>>,
    pub error: Option<String>,
    scan: Option<Rc<()>>,
    scan_incremental: bool,
    rescan: bool,
    pending: BTreeSet<PathBuf>,
    buffers: BTreeMap<PathBuf, SharedString>,
}

impl Index {
    pub fn busy(&self) -> bool {
        self.scan.is_some()
    }

    fn owns(&self, root: &Path) -> bool {
        !root.as_os_str().is_empty() && self.root.as_deref() == Some(root)
    }

    fn scan_patterns(&self) -> Option<Vec<TodoPattern>> {
        if let Some(filter) = &self.selected_filter {
            return self.patterns.as_ref().map(|rows| {
                rows.iter()
                    .filter(|p| filter.patterns.contains(&p.name))
                    .cloned()
                    .collect()
            });
        }
        self.selected
            .as_ref()
            .map(|p| vec![p.clone()])
            .or_else(|| self.patterns.clone())
    }

    fn finish(
        &mut self,
        root: &Path,
        ticket: &Rc<()>,
        paths: &BTreeSet<PathBuf>,
        result: Result<Vec<TodoMatch>, String>,
    ) -> bool {
        if !self.owns(root) || !self.scan.as_ref().is_some_and(|t| Rc::ptr_eq(t, ticket)) {
            return false;
        }
        self.scan = None;
        self.scan_incremental = false;
        if self.rescan {
            self.rescan = false;
            self.error = None;
            self.pending.clear();
            return true;
        }
        match result {
            Ok(items) => {
                if paths.is_empty() {
                    self.items = Rc::new(items);
                } else {
                    let existing = Rc::make_mut(&mut self.items);
                    existing.retain(|item| !paths.contains(&item.path));
                    existing.extend(items);
                    existing.sort_by(cmp_match);
                }
                self.error = None;
            }
            Err(err) => self.error = Some(err),
        }
        !self.pending.is_empty()
    }
}

#[derive(Clone, Default)]
pub(crate) struct Draft {
    pub filter: String,
    pub pattern: String,
    pub editing: Option<TodoPattern>,
    pub regex: bool,
    pub expanded: bool,
    pub error: Option<String>,
}

pub(crate) fn index() -> Signal<Index> {
    crate::projects::local::<Index>()
}

pub(crate) fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}

pub(super) fn reset() {
    index().set(Index::default());
    draft().set(Draft::default());
}

fn current_root() -> PathBuf {
    untracked(super::current_project_root)
}

/// Scanner columns are 1-based UTF-16 code-unit offsets matching the embedded editor.
/// Clamp stale or mid-surrogate positions cleanly to valid UTF-16 character boundaries.
pub(crate) fn column(source: &str, item: &TodoMatch) -> u32 {
    let target = item.column.saturating_sub(1);
    source
        .lines()
        .nth(item.line.saturating_sub(1) as usize)
        .map_or(target, |line| {
            let mut units = 0u32;
            for ch in line.chars() {
                let next = units + ch.len_utf16() as u32;
                if next > target {
                    break;
                }
                units = next;
            }
            units
        })
}

pub(crate) fn navigate(item: &TodoMatch) {
    super::open_diagnostic_location(item.path.clone(), item.line, item.column);
    super::state().update(|s| {
        let Some(file) = s
            .active_file_index
            .and_then(|i| s.files.get(i))
            .filter(|f| f.full_path == item.path)
        else {
            return;
        };
        let target = (item.line.saturating_sub(1), item.column.saturating_sub(1));
        if let Some(content) = file.content.as_deref()
            && s.pending_jump == Some(target)
        {
            let clamped = column(content, item) + 1;
            if clamped != item.column {
                super::navigation::request(s, item.line, clamped);
            }
        }
    });
}

pub(crate) fn buffer(path: &Path) -> Option<SharedString> {
    super::state().with(|s| {
        s.open_tabs
            .iter()
            .filter_map(|i| s.files.get(*i))
            .find(|f| f.full_path == path)?
            .content
            .clone()
    })
}

pub(crate) fn pattern(rule: &TodoRule) -> TodoPattern {
    TodoPattern {
        name: rule.pattern.clone(),
        pattern: if rule.case_sensitive {
            rule.pattern.clone()
        } else {
            format!("(?i:{})", rule.pattern)
        },
        regex: true,
    }
}

pub(crate) fn refresh_all() {
    let root = current_root();
    if root.as_os_str().is_empty() {
        if index().with_untracked(|s| s.root.is_some()) {
            reset();
        }
        return;
    }
    if !index().with_untracked(|s| s.owns(&root)) {
        reset();
    }
    if let Some(rules) = super::editor_pref(|p| p.customization.todo.clone()) {
        close_editor();
        replace_patterns(root, rules.rules.iter().map(pattern).collect());
        return;
    }
    match app_services().project.load_todo_patterns(&root) {
        Ok(patterns) => replace_patterns(root, patterns),
        Err(err) => index().set(Index {
            root: Some(root),
            error: Some(err.to_string()),
            ..Default::default()
        }),
    }
}

fn buffers() -> BTreeMap<PathBuf, SharedString> {
    super::state().with(|s| {
        s.open_tabs
            .iter()
            .filter_map(|&i| {
                let file = s.files.get(i)?;
                if !file.dirty || !file.full_path.starts_with(&s.project.root) {
                    return None;
                }
                Some((file.full_path.clone(), file.content.clone()?))
            })
            .collect()
    })
}

fn changed_buffers(
    before: &BTreeMap<PathBuf, SharedString>,
    after: &BTreeMap<PathBuf, SharedString>,
) -> Vec<PathBuf> {
    before
        .keys()
        .chain(after.keys())
        .filter(|p| before.get(*p) != after.get(*p))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Reconcile on remount as well as while typing. Dropping a dirty tab must
/// expose the on-disk markers again, including a file removed externally.
pub(crate) fn watch_buffers() {
    let current = computed(buffers);
    effect(move || {
        let snapshot = current.get();
        let root = current_root();
        let changed = index().with_untracked(|s| changed_buffers(&s.buffers, &snapshot));
        if changed.is_empty() {
            return;
        }
        let task = set_timeout(std::time::Duration::from_millis(140), move || {
            if root != current_root()
                || untracked(buffers) != snapshot
                || !index().with_untracked(|s| s.owns(&root))
            {
                return;
            }
            index().update(|s| s.buffers = snapshot);
            refresh_files(&changed);
        });
        cleanup(move || task.cancel());
    });
}

fn replace_patterns(root: PathBuf, patterns: Vec<TodoPattern>) {
    let selected = index()
        .with_untracked(|s| s.selected.clone())
        .filter(|p| patterns.contains(p));
    let rules = super::editor_pref(|p| p.customization.todo.clone());
    let selected_filter = index()
        .with_untracked(|s| s.selected_filter.clone())
        .filter(|f| rules.as_ref().is_some_and(|r| r.filters.contains(f)));
    let snapshot = untracked(buffers);
    let (same_full_in_flight, busy) = index().with_untracked(|s| {
        let busy = s.owns(&root) && s.busy();
        let same = busy
            && !s.scan_incremental
            && !s.rescan
            && s.patterns.as_deref() == Some(patterns.as_slice())
            && s.selected == selected
            && s.selected_filter == selected_filter
            && s.rules == rules
            && s.buffers == snapshot
            && s.pending.is_empty();
        (same, busy)
    });
    if same_full_in_flight {
        return;
    }
    if busy {
        index().update(|s| {
            s.patterns = Some(patterns);
            s.selected = selected;
            s.rules = rules;
            s.selected_filter = selected_filter;
            s.buffers = snapshot;
            s.pending.clear();
            s.error = None;
            s.rescan = true;
        });
        return;
    }
    index().set(Index {
        root: Some(root.clone()),
        patterns: Some(patterns),
        selected,
        rules,
        selected_filter,
        buffers: snapshot,
        ..Default::default()
    });
    scan(root);
}

pub(crate) fn choose_filter(filter: TodoFilter) {
    if index().with_untracked(|s| {
        s.rules
            .as_ref()
            .is_none_or(|r| !r.filters.contains(&filter))
    }) {
        return;
    }
    choose_rules(None, Some(filter));
}

pub(crate) fn choose(pattern: Option<TodoPattern>) {
    choose_rules(pattern, None);
}

fn choose_rules(pattern: Option<TodoPattern>, filter: Option<TodoFilter>) {
    let root = current_root();
    if !index().with_untracked(|s| {
        s.owns(&root)
            && s.patterns
                .as_ref()
                .is_some_and(|rules| pattern.as_ref().is_none_or(|p| rules.contains(p)))
    }) {
        return;
    }
    close_editor();
    if index().with_untracked(|s| s.selected == pattern && s.selected_filter == filter) {
        return;
    }
    // Scan only the requested rule. Two expressions may share a display name
    // or match the same line, so filtering a flattened result loses matches.
    let busy = index().with_untracked(Index::busy);
    index().update(|s| {
        s.selected = pattern;
        s.selected_filter = filter;
        s.pending.clear();
        s.items = Rc::default();
        s.error = None;
        if busy {
            s.rescan = true;
        } else {
            s.scan = None;
        }
    });
    if !busy {
        scan(root);
    }
}

pub(crate) fn close_editor() {
    draft().update(|s| {
        s.expanded = false;
        s.editing = None;
        s.pattern.clear();
        s.regex = false;
        s.error = None;
    });
}

fn scan(root: PathBuf) {
    if index().with_untracked(Index::busy) {
        index().update(|s| s.rescan = true);
        return;
    }
    let Some(patterns) = index().with_untracked(Index::scan_patterns) else {
        return;
    };
    if patterns.is_empty() {
        return;
    }
    let ticket = Rc::new(());
    let mut files = BTreeSet::new();
    index().update(|s| {
        files = std::mem::take(&mut s.pending);
        s.scan = Some(ticket.clone());
        s.scan_incremental = !files.is_empty();
    });
    let project = app_services().project;
    let target = root.clone();
    let paths = files.clone();
    let overlays = untracked(buffers);
    let multiline = index().with_untracked(|s| s.rules.as_ref().is_none_or(|r| r.multiline));
    background_task(
        move |_| {
            let mut items = Vec::new();
            let paths = if paths.is_empty() {
                items = project
                    .scan_todo_patterns(&target, false, &patterns, multiline)
                    .map_err(|e| e.to_string())?;
                items.retain(|item| !overlays.contains_key(&item.path));
                overlays.keys().cloned().collect()
            } else {
                paths
            };
            for path in paths {
                let scanned = if let Some(text) = overlays.get(&path) {
                    project.scan_todo_buffer(&path, text, &patterns, multiline)
                } else {
                    project.scan_todo_patterns(&path, true, &patterns, multiline)
                };
                items.extend(scanned.map_err(|e| e.to_string())?);
            }
            if !overlays.is_empty() {
                items.sort_by(cmp_match);
            }
            Ok(items)
        },
        move |result| {
            if current_root() != root {
                return;
            }
            let mut more = false;
            index().update(|s| more = s.finish(&root, &ticket, &files, result));
            if more {
                if index().with_untracked(|s| s.error.is_some()) {
                    refresh_all();
                } else {
                    scan(root);
                }
            }
        },
    );
}

pub(super) fn refresh_file(path: &Path) {
    refresh_files(&[path.to_owned()]);
}

pub(super) fn refresh_files(paths: &[PathBuf]) {
    let root = current_root();
    // Do not start a project scan until the user has opened the TODO tool.
    if !index().with_untracked(|s| s.owns(&root)) {
        return;
    }
    let changed = paths
        .iter()
        .filter(|path| path.starts_with(&root))
        .cloned()
        .collect::<BTreeSet<_>>();
    if paths.is_empty() || changed.contains(&root.join(".opendeveco/editor-support.json")) {
        refresh_all();
        return;
    }
    if changed.is_empty() {
        return;
    }
    if index().with_untracked(|s| {
        s.error.is_some()
            || s.items.iter().any(|item| {
                item.path
                    .ancestors()
                    .skip(1)
                    .any(|dir| changed.contains(dir))
            })
    }) {
        refresh_all();
        return;
    }
    if index().with_untracked(|s| s.patterns.as_ref().is_none_or(Vec::is_empty)) {
        return;
    }
    index().update(|s| s.pending.extend(changed));
    if !index().with_untracked(Index::busy) {
        scan(root);
    }
}

fn invalid(message: String) {
    draft().update(|s| s.error = Some(message));
}

pub(crate) fn edit_pattern(pattern: &TodoPattern) {
    draft().update(|s| {
        s.editing = Some(pattern.clone());
        s.regex = pattern.regex;
        s.pattern = pattern.pattern.clone();
        s.error = None;
    });
}
pub(crate) fn add_pattern() {
    let (pattern, regex) = draft().with_untracked(|s| (s.pattern.trim().to_owned(), s.regex));
    if pattern.is_empty() {
        return;
    }
    let editing = draft().with_untracked(|s| s.editing.clone());
    if let Some(old) = editing.as_ref()
        && index().with_untracked(|s| s.patterns.as_ref().is_none_or(|rows| !rows.contains(old)))
    {
        invalid(nsh_core::t!("todo.changed"));
        return;
    }
    if regex && let Err(err) = regex::Regex::new(&pattern) {
        invalid(format!("{}: {err}", nsh_core::t!("todo.invalid_regex")));
        return;
    }
    if index().with_untracked(|s| {
        s.patterns.as_ref().is_some_and(|p| {
            p.iter()
                .any(|v| Some(v) != editing.as_ref() && v.regex == regex && v.pattern == pattern)
        })
    }) {
        invalid(nsh_core::t!("todo.duplicate").to_string());
        return;
    }
    if save(move |next| {
        let item = TodoPattern {
            name: pattern.clone(),
            pattern,
            regex,
        };
        if let Some(old) = editing {
            if let Some(existing) = next.iter_mut().find(|v| **v == old) {
                *existing = item
            }
        } else {
            next.push(item)
        }
    }) {
        draft().update(|s| {
            s.pattern.clear();
            s.editing = None;
            s.regex = false;
        });
    }
}

pub(crate) fn remove_pattern(pattern: &TodoPattern) {
    if save(|next| next.retain(|p| p != pattern))
        && draft().with_untracked(|s| s.editing.as_ref() == Some(pattern))
    {
        draft().update(|s| {
            s.editing = None;
            s.pattern.clear();
            s.regex = false;
        });
    }
}

fn save(change: impl FnOnce(&mut Vec<TodoPattern>)) -> bool {
    let root = current_root();
    let Some(mut patterns) = index().with_untracked(|s| {
        if s.owns(&root) {
            s.patterns.clone()
        } else {
            None
        }
    }) else {
        return false;
    };
    if super::has_dirty_path(|p| p == root.join(".opendeveco/editor-support.json")) {
        invalid(nsh_core::t!("lookup.dirty"));
        return false;
    }
    let project = app_services().project;
    match project.load_todo_patterns(&root) {
        Ok(current) if current == patterns => {}
        Ok(_) => {
            refresh_all();
            invalid(nsh_core::t!("todo.changed").to_string());
            return false;
        }
        Err(err) => {
            invalid(err.to_string());
            return false;
        }
    }
    change(&mut patterns);
    if let Err(err) = project.save_todo_patterns(&root, &patterns) {
        invalid(format!("{}: {err}", nsh_core::t!("todo.save_failed")));
        return false;
    }
    draft().update(|s| s.error = None);
    replace_patterns(root, patterns);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{controls::button, panels::todo::todo_panel, store};
    use nsh_testing::Headless;
    use std::time::Duration;

    fn marker(file: &str) -> TodoMatch {
        TodoMatch {
            path: file.into(),
            line: 1,
            column: 2,
            name: "TODO".into(),
            text: "TODO edit".into(),
        }
    }

    #[test]
    fn named_filters_scan_only_selected_expressions_and_preserve_case_options() {
        let mut rules = TodoRules::default();
        rules.rules[1].case_sensitive = true;
        let selected = rules.rules[1].pattern.clone();
        let mut state = Index {
            patterns: Some(rules.rules.iter().map(pattern).collect()),
            selected_filter: Some(TodoFilter {
                name: "Review".to_owned(),
                patterns: vec![selected.clone()],
            }),
            ..Default::default()
        };
        let scoped = state.scan_patterns().unwrap();
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].pattern, selected);
        let regex = regex::Regex::new(&scoped[0].pattern).unwrap();
        assert!(regex.is_match("fixme here"));
        assert!(!regex.is_match("FIXME here"));
        state.selected_filter = None;
        let all = state.scan_patterns().unwrap();
        assert_eq!(all.len(), 2);
        assert!(
            regex::Regex::new(&all[0].pattern)
                .unwrap()
                .is_match("TODO this")
        );
    }

    #[test]
    fn obsolete_scans_cannot_replace_a_reopened_project_or_its_errors() {
        let stale = Rc::new(());
        let ticket = Rc::new(());
        let mut s = Index {
            root: Some("demo".into()),
            scan: Some(ticket.clone()),
            ..Default::default()
        };
        let files = BTreeSet::new();
        s.finish(
            Path::new("demo"),
            &stale,
            &files,
            Ok(vec![marker("demo/A")]),
        );
        s.finish(Path::new("other"), &ticket, &files, Err("old".into()));
        assert!(s.busy());
        assert!(s.error.is_none());
        assert!(s.items.is_empty());
        s.finish(Path::new("demo"), &ticket, &files, Err("failed".into()));
        assert!(!s.busy());
        assert_eq!(s.error.as_deref(), Some("failed"));
    }

    #[test]
    fn queued_changes_replace_only_affected_files_and_remove_deleted_rows() {
        let root = Path::new("demo");
        let ticket = Rc::new(());
        let mut s = Index {
            root: Some(root.into()),
            scan: Some(ticket.clone()),
            pending: ["demo/A".into(), "demo/B".into()].into(),
            ..Default::default()
        };
        assert!(s.finish(
            root,
            &ticket,
            &BTreeSet::new(),
            Ok(vec![marker("demo/A"), marker("demo/C")]),
        ));
        let files = std::mem::take(&mut s.pending);
        let incremental = Rc::new(());
        s.scan = Some(incremental.clone());
        assert!(!s.finish(root, &incremental, &files, Ok(vec![marker("demo/B")])));
        assert_eq!(*s.items, [marker("demo/B"), marker("demo/C")]);

        // Incremental updates with multiple markers on the same line sort by column ascending.
        let mut todo_later = marker("demo/A");
        todo_later.column = 17;
        todo_later.text = "TODO second".into();
        let mut fixme_first = marker("demo/A");
        fixme_first.column = 4;
        fixme_first.name = "FIXME".into();
        fixme_first.text = "FIXME first;".into();
        let col_ticket = Rc::new(());
        s.scan = Some(col_ticket.clone());
        let file_a = BTreeSet::from([PathBuf::from("demo/A")]);
        assert!(!s.finish(
            root,
            &col_ticket,
            &file_a,
            Ok(vec![todo_later.clone(), fixme_first.clone()]),
        ));
        assert_eq!(&s.items[0..2], &[fixme_first, todo_later]);
    }

    #[test]
    fn changed_buffers_track_edits_and_discards_and_convert_multibyte_markers() {
        let before = BTreeMap::from([
            (PathBuf::from("first/A"), SharedString::from("TODO initial")),
            (PathBuf::from("first/B"), SharedString::from("FIXME")),
        ]);
        let mut after = before.clone();
        after.remove(Path::new("first/B"));
        after.insert("first/C".into(), "TODO".into());
        assert_eq!(
            changed_buffers(&before, &after),
            vec![PathBuf::from("first/B"), PathBuf::from("first/C")]
        );
        let mut entry = marker("first/A");
        entry.column = 7;
        assert_eq!(column("😃 // TODO", &entry), 6);

        let multi_source =
            "// 😀 TODO demo\n// 🚀🔥🧪 FIXME check\n// 中文说明 TODO demo\n// TODO demo\n";
        for (line, col, expected_zero_based) in [(1, 7, 6), (2, 11, 10), (3, 9, 8), (4, 4, 3)] {
            let mut item = marker("first/A");
            item.line = line;
            item.column = col;
            assert_eq!(column(multi_source, &item), expected_zero_based);
        }
        // Mid-surrogate snaps back to the character start; past-EOL clamps to line UTF-16 length.
        entry.column = 2;
        assert_eq!(column("😃 // TODO", &entry), 0);
        entry.column = 99;
        assert_eq!(column("😃 // TODO", &entry), 10);
    }

    #[component]
    fn MarkerHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        let root = PathBuf::from("demo");
        store::state().update(|s| {
            s.project.root = root.clone();
            for file in &mut s.files {
                file.full_path = root.join(&file.full_path);
                file.content = Some("xTODO edit".into());
            }
        });
        index().set(Index {
            root: Some(root),
            patterns: Some(TodoPattern::defaults()),
            items: Rc::new(vec![marker("demo/active.ets"), marker("demo/inactive.rs")]),
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("Active {}", store::active_file_index().unwrap_or(999))
            }))
            .child(text(|| {
                if store::show_settings_modal()
                    && store::settings_page() == store::SettingsPage::Todo
                {
                    "Settings Todo"
                } else {
                    "Workspace"
                }
            }))
            .child(view().w_full().min_h(px(0.)).flex_1().child(todo_panel()))
    }

    #[test]
    fn scopes_navigation_disclosure_preview_and_edit_filters_work_together() -> Result<(), String> {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MarkerHarness>());
        cfg.viewport = nsh_engine::Size::new(px(1080.), px(540.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("Found 2 TODO items in 2 files")?;
        app.wait_for("id:todo.no-preview")?;
        assert!(!app.screen().enabled("id:todo.previous")?);
        app.press("id:todo.collapse")?;
        assert_eq!(app.screen().count("id:todo.match")?, 0);
        app.press("id:todo.expand")?;
        app.press("id:todo.match >> nth=1")?;
        app.wait_for("id:todo.preview-source")?;
        app.wait_for("Active 0")?;
        app.press("id:todo.previous")?;
        app.press("id:todo.next")?;
        app.wait_for("Active 1")?;
        app.press("id:todo.preview-toggle")?;
        app.wait_for_gone("id:todo.preview-source", Duration::from_secs(2))?;
        app.press("id:todo.current")?;
        app.wait_for("inactive.rs")?;
        assert_eq!(app.screen().count("id:todo.match")?, 1);
        assert_eq!(app.screen().count("Group By")?, 0);
        app.press("id:todo.scope")?;
        app.wait_for("id:scope.configure")?;
        app.wait_for("Found 2 TODO items in 2 files")?;
        app.press("id:todo.changelist")?;
        app.wait_for("Found 0 TODO items in 0 files")?;
        assert!(!app.screen().enabled("id:todo.next")?);
        app.press("id:todo.project")?;
        app.press("id:todo.autoscroll")?;
        app.press("id:todo.match >> nth=0")?;
        app.wait_for("Active 0")?;
        app.press("Filter TODO Items")?;
        app.press("Edit Filters")?;
        app.wait_for("Settings Todo")
    }

    #[component]
    fn TodoHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::state().update(|s| s.project.root = "first".into());
        view()
            .size_full()
            .flex_col()
            .child(
                button()
                    .test_id("switch")
                    .h(px(26.))
                    .child(text("Switch"))
                    .on_press(|| {
                        store::state().update(|s| s.project.root = "second".into());
                    }),
            )
            .child(text(|| {
                let patterns = index().with(Index::scan_patterns).unwrap_or_default();
                format!(
                    "Scan {}",
                    patterns
                        .iter()
                        .map(|p| p.pattern.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                )
            }))
            .child(view().flex_1().w_full().min_h(px(0.)).child(todo_panel()))
    }

    #[test]
    fn choosing_a_pattern_and_showing_all_do_not_modify_the_stored_rules() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TodoHarness>());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Scan TODO,FIXME")?;
        app.press("Filter TODO Items")?;
        app.wait_for("FIXME")?;
        app.press("FIXME")?;
        app.wait_for("Scan FIXME")?;
        app.wait_for_gone("Edit Filters", Duration::from_secs(1))?;
        app.press("id:todo.refresh")?;
        app.wait_for("Scan FIXME")?;
        app.press("Filter TODO Items")?;
        app.press("Show All")?;
        app.wait_for("Scan TODO,FIXME")?;
        app.wait_for_gone("Edit Filters", Duration::from_secs(1))?;
        app.press("Filter TODO Items")?;
        app.press("Project Patterns…")?;
        app.wait_for_gone("Show All", Duration::from_secs(2))?;
        app.type_text("id:todo.new-pattern", "uncommitted")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:todo.new-pattern", Duration::from_secs(2))
    }

    #[test]
    fn project_marker_editor_updates_an_existing_rule_and_keeps_invalid_edits() -> Result<(), String>
    {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TodoHarness>());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Scan TODO,FIXME")?;
        app.press("Filter TODO Items")?;
        app.press("Project Patterns…")?;
        app.press("id:todo.edit >> nth=0")?;
        app.clear("id:todo.new-pattern")?;
        app.type_text("id:todo.new-pattern", "FIXME")?;
        app.press("id:todo.add")?;
        app.wait_for("id:todo.pattern-error")?;
        app.clear("id:todo.new-pattern")?;
        app.type_text("id:todo.new-pattern", "NOTE")?;
        app.press("id:todo.add")?;
        app.wait_for("Scan NOTE,FIXME")?;
        assert_eq!(app.screen().count("id:todo.remove")?, 2);
        Ok(())
    }

    #[test]
    fn narrow_toolbar_validates_and_removes_markers_and_resets_between_projects()
    -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TodoHarness>());
        config.viewport = nsh_engine::Size::new(px(310.), px(288.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Found 0 TODO items in 0 files")?;
        app.press("Filter TODO Items")?;
        app.wait_for("Show All")?;
        app.press("Project Patterns…")?;
        app.wait_for_gone("Show All", Duration::from_secs(2))?;
        for target in [
            "id:todo.filter",
            "id:todo.refresh",
            "id:todo.add",
            "id:todo.patterns",
        ] {
            let layout = app.screen().layout(target)?.unwrap();
            assert!(!layout.clipped && !layout.hidden, "{target}");
        }
        app.press("Regex")?;
        app.type_text("id:todo.new-pattern", "(")?;
        app.press("id:todo.add")?;
        app.wait_for("id:todo.pattern-error")?;
        app.press("id:switch")?;
        app.wait_for_gone("id:todo.pattern-error", Duration::from_secs(2))?;
        app.press("Filter TODO Items")?;
        app.press("Project Patterns…")?;
        app.wait_for_gone("Show All", Duration::from_secs(2))?;
        assert!(!app.screen().enabled("id:todo.add")?);
        app.wait_for("FIXME")?;
        assert_eq!(app.screen().count("id:todo.remove")?, 2);
        app.press("id:todo.remove >> nth=0")?;
        assert_eq!(app.screen().count("id:todo.remove")?, 1);
        Ok(())
    }

    #[derive(Default)]
    struct GateState {
        blocked: bool,
        calls: usize,
        active: usize,
        max_active: usize,
        items: Vec<TodoMatch>,
    }

    type SharedGate = std::sync::Arc<(std::sync::Mutex<GateState>, std::sync::Condvar)>;

    struct ScanGate {
        state: SharedGate,
    }

    impl Drop for ScanGate {
        fn drop(&mut self) {
            let (lock, cv) = &*self.state;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.blocked = false;
            cv.notify_all();
        }
    }

    struct BlockingScanProject {
        base: std::sync::Arc<dyn open_deveco_core::ProjectService>,
        gate: SharedGate,
    }

    impl open_deveco_core::ProjectService for BlockingScanProject {
        fn name(&self) -> &'static str {
            self.base.name()
        }
        fn detect_project(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            self.base.detect_project(root)
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            self.base.list_recent_projects()
        }
        fn save_recent_project(
            &self,
            info: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_recent_project(info)
        }
        fn load_watches(&self, root: &Path) -> open_deveco_core::CoreResult<Vec<String>> {
            self.base.load_watches(root)
        }
        fn save_watches(
            &self,
            root: &Path,
            watches: &[String],
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_watches(root, watches)
        }
        fn load_breakpoints(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::DebugBreakpoints> {
            self.base.load_breakpoints(root)
        }
        fn save_breakpoints(
            &self,
            root: &Path,
            state: &open_deveco_core::DebugBreakpoints,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_breakpoints(root, state)
        }
        fn list_project_files(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            self.base.list_project_files(root)
        }
        fn read_project_file(&self, path: &Path) -> open_deveco_core::CoreResult<String> {
            self.base.read_project_file(path)
        }
        fn write_project_file(
            &self,
            path: &Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.write_project_file(path, content)
        }
        fn rename_project_file(&self, from: &Path, to: &Path) -> open_deveco_core::CoreResult<()> {
            self.base.rename_project_file(from, to)
        }
        fn create_project_entry(
            &self,
            root: &Path,
            path: &Path,
            dir: bool,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.create_project_entry(root, path, dir)
        }
        fn delete_project_entry(
            &self,
            root: &Path,
            path: &Path,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.delete_project_entry(root, path)
        }
        fn index_resources(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            self.base.index_resources(root)
        }
        fn extract_outline(
            &self,
            path: &Path,
            source: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            self.base.extract_outline(path, source)
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.base.load_toolchain_settings()
        }
        fn save_toolchain_settings(
            &self,
            settings: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_toolchain_settings(settings)
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.base.load_ui_locale()
        }
        fn save_ui_locale(&self, locale: Option<&str>) -> open_deveco_core::CoreResult<()> {
            self.base.save_ui_locale(locale)
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            self.base.load_log_level()
        }
        fn save_log_level(
            &self,
            level: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            self.base.save_log_level(level)
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            self.base.detect_toolchain_settings()
        }
        fn watch_workspace(&self, root: &Path) -> open_deveco_core::CoreResult<()> {
            self.base.watch_workspace(root)
        }
        fn take_workspace_changed(&self) -> bool {
            self.base.take_workspace_changed()
        }
        fn resolve_resource(
            &self,
            root: &Path,
            expr: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            self.base.resolve_resource(root, expr)
        }
        fn scan_todo_patterns(
            &self,
            _path: &Path,
            _is_file: bool,
            patterns: &[TodoPattern],
            _multiline: bool,
        ) -> open_deveco_core::CoreResult<Vec<TodoMatch>> {
            let (lock, cv) = &*self.gate;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.calls += 1;
            guard.active += 1;
            guard.max_active = guard.max_active.max(guard.active);
            cv.notify_all();
            while guard.blocked {
                guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
            guard.active -= 1;
            let matches = guard
                .items
                .iter()
                .filter(|item| patterns.iter().any(|p| p.name == item.name))
                .cloned()
                .collect();
            cv.notify_all();
            Ok(matches)
        }
    }

    static CONCURRENT_GATE: std::sync::Mutex<Option<SharedGate>> = std::sync::Mutex::new(None);

    #[component]
    fn ReopenSerializationHarness() -> impl IntoElement {
        let gate = CONCURRENT_GATE.lock().unwrap().clone().unwrap();
        let mut services = crate::services::test_services();
        services.project = std::sync::Arc::new(BlockingScanProject {
            base: services.project.clone(),
            gate: gate.clone(),
        });
        let visible = signal(true);
        crate::projects::mount_test_panel(
            4020,
            "todo-serialize",
            PathBuf::from("serialize-proj"),
            services,
            crate::Appearance::Light,
            move || {
                view()
                    .size_full()
                    .flex_col()
                    .child(
                        view()
                            .flex_row()
                            .gap_1()
                            .child(crate::controls::secondary_button(
                                "Toggle Panel",
                                move || {
                                    visible.set(!visible.get_untracked());
                                },
                            ))
                            .child(crate::controls::secondary_button(
                                "Release Scan",
                                move || {
                                    let (lock, cv) = &*gate;
                                    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                                    guard.blocked = false;
                                    cv.notify_all();
                                },
                            ))
                            .child(crate::controls::secondary_button("Filter Fixme", || {
                                let pattern = index().with_untracked(|s| {
                                    s.patterns.as_ref().and_then(|rows| rows.get(1).cloned())
                                });
                                choose(pattern);
                            })),
                    )
                    .child(text(|| {
                        let busy = index().with(|s| s.busy());
                        let count = index().with(|s| s.items.len());
                        format!("Busy:{busy} Items:{count}")
                    }))
                    .child(when(move || visible.get(), todo_panel))
            },
        )
    }

    #[test]
    fn reopening_and_switching_filters_never_stack_concurrent_todo_scans() -> Result<(), String> {
        let gate = std::sync::Arc::new((
            std::sync::Mutex::new(GateState {
                blocked: true,
                calls: 0,
                active: 0,
                max_active: 0,
                items: vec![
                    TodoMatch {
                        path: "serialize-proj/src/Main.ets".into(),
                        line: 1,
                        column: 4,
                        name: "TODO".into(),
                        text: "TODO keep".into(),
                    },
                    TodoMatch {
                        path: "serialize-proj/src/Main.ets".into(),
                        line: 2,
                        column: 4,
                        name: "FIXME".into(),
                        text: "FIXME target".into(),
                    },
                ],
            }),
            std::sync::Condvar::new(),
        ));
        let _guard = ScanGate {
            state: gate.clone(),
        };
        *CONCURRENT_GATE.lock().unwrap() = Some(gate.clone());
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                *CONCURRENT_GATE.lock().unwrap() = None;
            }
        }
        let _clear = Clear;

        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ReopenSerializationHarness,
        >());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("Busy:true Items:0")?;
        {
            let (lock, cv) = &*gate;
            let mut guard = lock.lock().unwrap();
            while guard.calls == 0 {
                guard = cv.wait(guard).unwrap();
            }
            assert_eq!(guard.calls, 1);
            assert_eq!(guard.max_active, 1);
        }

        // Reopen while scan #1 is still in flight -> no duplicate scan spawned.
        app.press("Toggle Panel")?;
        app.wait_for_gone("id:todo-panel", Duration::from_secs(1))?;
        app.press("Toggle Panel")?;
        app.wait_for("id:todo-panel")?;
        app.press("id:todo.refresh")?;
        assert_eq!(gate.0.lock().unwrap().calls, 1);
        assert_eq!(gate.0.lock().unwrap().max_active, 1);

        // Request a different filter while scan #1 is in flight -> queued sequentially, not concurrent.
        app.press("Filter Fixme")?;
        assert_eq!(gate.0.lock().unwrap().calls, 1);
        assert_eq!(gate.0.lock().unwrap().max_active, 1);

        // Unblock scans so queued sequential scan completes without ever running two scans concurrently.
        app.press("Release Scan")?;
        app.wait_for("Busy:false Items:1")?;
        app.wait_for("Found 1 TODO item in 1 file")?;
        let state = gate.0.lock().unwrap();
        assert_eq!(state.calls, 2);
        assert_eq!(state.max_active, 1);
        Ok(())
    }
}
