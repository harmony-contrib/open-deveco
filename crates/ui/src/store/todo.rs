//! Per-project TODO index. Serialize incremental scans so saves made while a
//! scan is in flight are replayed against its result, including deletions.
use crate::{plugins::background_task, services::app_services};
use nsh_core::prelude::*;
use open_deveco_core::{
    TodoMatch, TodoPattern,
    model::{TodoFilter, TodoRule, TodoRules},
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    rc::Rc,
};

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
    pending: BTreeSet<PathBuf>,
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
        match result {
            Ok(items) => {
                if paths.is_empty() {
                    self.items = Rc::new(items);
                } else {
                    let existing = Rc::make_mut(&mut self.items);
                    existing.retain(|item| !paths.contains(&item.path));
                    existing.extend(items);
                    existing.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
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
    if !index().with_untracked(|s| s.owns(&root)) {
        reset();
    }
    if root.as_os_str().is_empty() {
        return;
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

fn replace_patterns(root: PathBuf, patterns: Vec<TodoPattern>) {
    let selected = index()
        .with_untracked(|s| s.selected.clone())
        .filter(|p| patterns.contains(p));
    let rules = super::editor_pref(|p| p.customization.todo.clone());
    let selected_filter = index()
        .with_untracked(|s| s.selected_filter.clone())
        .filter(|f| rules.as_ref().is_some_and(|r| r.filters.contains(f)));
    index().set(Index {
        root: Some(root.clone()),
        patterns: Some(patterns),
        selected,
        rules,
        selected_filter,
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
    index().update(|s| {
        s.selected = pattern;
        s.selected_filter = filter;
        s.pending.clear();
        s.items = Rc::default();
        s.error = None;
    });
    scan(root);
}

pub(crate) fn close_editor() {
    draft().update(|s| {
        s.expanded = false;
        s.pattern.clear();
        s.regex = false;
        s.error = None;
    });
}

fn scan(root: PathBuf) {
    let Some(patterns) = index().with_untracked(Index::scan_patterns) else {
        return;
    };
    if patterns.is_empty() {
        return;
    }
    let ticket = Rc::new(());
    let mut files = BTreeSet::new();
    index().update(|s| {
        s.scan = Some(ticket.clone());
        files = std::mem::take(&mut s.pending);
    });
    let project = app_services().project;
    let target = root.clone();
    let paths = files.clone();
    let multiline = index().with_untracked(|s| s.rules.as_ref().is_none_or(|r| r.multiline));
    background_task(
        move |_| {
            if paths.is_empty() {
                return project
                    .scan_todo_patterns(&target, false, &patterns, multiline)
                    .map_err(|e| e.to_string());
            }
            let mut items = Vec::new();
            for path in paths {
                items.extend(
                    project
                        .scan_todo_patterns(&path, true, &patterns, multiline)
                        .map_err(|e| e.to_string())?,
                );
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

pub(crate) fn add_pattern() {
    let (pattern, regex) = draft().with_untracked(|s| (s.pattern.trim().to_owned(), s.regex));
    if pattern.is_empty() {
        return;
    }
    if regex && let Err(err) = regex::Regex::new(&pattern) {
        invalid(format!("{}: {err}", nsh_core::t!("todo.invalid_regex")));
        return;
    }
    if index().with_untracked(|s| {
        s.patterns
            .as_ref()
            .is_some_and(|p| p.iter().any(|v| v.regex == regex && v.pattern == pattern))
    }) {
        invalid(nsh_core::t!("todo.duplicate").to_string());
        return;
    }
    if save(move |next| {
        next.push(TodoPattern {
            name: pattern.clone(),
            pattern,
            regex,
        })
    }) {
        draft().update(|s| {
            s.pattern.clear();
            s.regex = false;
        });
    }
}

pub(crate) fn remove_pattern(pattern: &TodoPattern) {
    save(|next| next.retain(|p| p != pattern));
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
        app.press("Edit Filters")?;
        app.wait_for_gone("Show All", Duration::from_secs(2))?;
        app.type_text("id:todo.new-pattern", "uncommitted")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:todo.new-pattern", Duration::from_secs(2))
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
        app.press("Edit Filters")?;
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
        app.press("Edit Filters")?;
        app.wait_for_gone("Show All", Duration::from_secs(2))?;
        assert!(!app.screen().enabled("id:todo.add")?);
        app.wait_for("FIXME")?;
        assert_eq!(app.screen().count("id:todo.remove")?, 2);
        app.press("id:todo.remove >> nth=0")?;
        assert_eq!(app.screen().count("id:todo.remove")?, 1);
        Ok(())
    }
}
