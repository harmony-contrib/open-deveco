//! Editor source actions. All analysis runs behind the service interfaces.
//! Applying a preview is explicit; regular code edits remain unsaved buffers.
pub(crate) mod navigation;
pub(crate) mod reference;
use super::*;
use ArkAction::*;
use open_deveco_core::{
    TextPosition, TextRange,
    source::{ArkAction, SourcePlan},
};
use requests::Query;
use std::{fmt::Write, path::Path, sync::Arc};

pub(crate) const REFACTOR: &[(ArkAction, &str, &str)] = &[
    (Variable, "source.variable", "value"),
    (Constant, "source.constant", "constant"),
    (Method, "source.method", "extracted"),
    (Interface, "source.interface", "NewInterface"),
    (TypeAlias, "source.alias", "NewType"),
    (Builder, "source.builder", "buildContent"),
    (Component, "source.component", "ContentView"),
    (Resource, "source.resource", "label"),
];
pub(crate) const GENERATE: &[(ArkAction, &str, &str)] = &[
    (Constructor, "source.constructor", ""),
    (Getter, "source.getter", ""),
    (Setter, "source.setter", ""),
    (Accessors, "source.accessors", ""),
    (Implement, "source.implement", ""),
    (Export, "source.export", ""),
];

#[derive(Clone, Copy)]
pub(crate) enum Picker {
    Refactor,
    Generate,
    Empty(ElementRef),
}

#[derive(Clone, Default)]
pub(crate) struct Draft {
    pub picker: Option<Picker>,
    pub title: &'static str,
    pub parameter: String,
    pub needs_input: bool,
    pub preview: Option<SharedString>,
    pub error: Option<SharedString>,
    pub busy: bool,
    path: PathBuf,
    source: SharedString,
    range: TextRange,
    action: Option<ArkAction>,
    plan: Option<Arc<SourcePlan>>,
}
pub(crate) fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}
#[derive(Default)]
struct History(Option<Arc<SourcePlan>>);
pub(crate) fn reset() {
    close();
    crate::projects::local::<History>().set(History::default());
    navigation::reset();
    reference::reset();
}
pub(crate) fn available() -> bool {
    crate::plugins::source_open()
        && active_file_snapshot().is_some_and(|(p, _)| editable_script(&p))
}

fn editable_script(path: &Path) -> bool {
    script(path) && state().with(|s| !tree_view::readonly(s, path))
}

pub(super) fn blocked(s: &IdeState, path: &Path) -> bool {
    tree_view::readonly(s, path)
        || path.iter().any(|part| {
            part == ".."
                || part
                    .to_str()
                    .is_some_and(|p| p.eq_ignore_ascii_case(".git"))
        })
}

// Check every path before a batch can change the first document. A relative
// traversal could otherwise disguise a dependency under a writable prefix.
pub(super) fn check_writable<'a>(
    s: &IdeState,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Result<(), String> {
    for path in paths {
        if blocked(s, path) {
            return Err(format!(
                "{} · {}",
                nsh_core::t!("plugins.editor_readonly"),
                path.display()
            ));
        }
    }
    Ok(())
}
pub(crate) fn script(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()), Some("ets" | "ts"))
}
pub(crate) fn dismiss() {
    if let Some(Picker::Empty(origin)) = draft().with_untracked(|d| d.picker) {
        close();
        nsh_core::element::after_render(move || origin.focus());
        return;
    }
    close();
    // Focus the mounted editor before the popup's key scope is disposed.
    crate::editor::editing::target().focus_source();
}
fn close() {
    Query::Transform.cancel();
    draft().set(Draft::default());
}
pub(crate) fn visible() -> bool {
    draft().with(|d| !d.title.is_empty())
}
pub(crate) fn picker(generate: bool) {
    if !available() {
        return;
    }
    show_picker(if generate {
        Picker::Generate
    } else {
        Picker::Refactor
    });
}

pub(crate) fn empty_refactor(origin: ElementRef) {
    show_picker(Picker::Empty(origin));
}

fn show_picker(picker: Picker) {
    close();
    draft().set(Draft {
        title: match picker {
            Picker::Generate => "source.generate",
            Picker::Refactor | Picker::Empty(_) => "source.this",
        },
        picker: Some(picker),
        ..Default::default()
    });
}
fn selection() -> TextRange {
    crate::plugins::refactor_range().unwrap_or_else(|| {
        let (line, column) = cursor_position();
        let start = TextPosition { line, column };
        TextRange { start, end: start }
    })
}
pub(crate) fn start(action: ArkAction) {
    let Some((path, source)) = active_file_snapshot().filter(|(p, _)| editable_script(p)) else {
        return;
    };
    let Some(&(_, title, param)) = REFACTOR.iter().chain(GENERATE).find(|e| e.0 == action) else {
        return;
    };
    close();
    draft().set(Draft {
        title,
        parameter: param.into(),
        needs_input: !param.is_empty(),
        path,
        source,
        range: selection(),
        action: Some(action),
        ..Default::default()
    });
    if param.is_empty() {
        submit();
    }
}
pub(crate) fn move_active() {
    if let Some((path, _)) = active_file_snapshot() {
        move_entry(path, None);
    }
}
pub(crate) fn move_entry(path: PathBuf, to: Option<PathBuf>) {
    if let Err(msg) = state()
        .with_untracked(|s| check_writable(s, std::iter::once(path.as_path()).chain(to.as_deref())))
    {
        set_status_custom(msg);
        return;
    }
    close();
    let target = to.as_ref().unwrap_or(&path);
    let parameter = target
        .strip_prefix(current_project_root())
        .unwrap_or(target)
        .to_string_lossy()
        .into_owned();
    draft().set(Draft {
        title: "source.move",
        path,
        parameter,
        needs_input: true,
        ..Default::default()
    });
    if to.is_some() {
        submit();
    }
}
pub(crate) fn edit(value: String) {
    Query::Transform.cancel();
    draft().update(|d| {
        d.parameter = value;
        d.error = None;
        d.preview = None;
        d.plan = None;
        d.busy = false;
    });
}
fn preview(root: &Path, plan: &SourcePlan) -> String {
    let display = |p: &Path| {
        p.strip_prefix(root)
            .unwrap_or(p)
            .to_string_lossy()
            .into_owned()
    };
    let mut out = String::new();
    if let Some((a, b)) = &plan.rename {
        writeln!(out, "{} → {}", display(a), display(b)).unwrap();
    }
    for change in &plan.changes {
        writeln!(out, "\n{}", display(&change.path)).unwrap();
        let old = change
            .before
            .as_deref()
            .unwrap_or_default()
            .lines()
            .collect::<Vec<_>>();
        let new = change.after.lines().collect::<Vec<_>>();
        let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let tail = old[start..]
            .iter()
            .rev()
            .zip(new[start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        for (mark, lines) in [('-', &old), ('+', &new)] {
            for (i, line) in lines[start..lines.len() - tail].iter().enumerate() {
                writeln!(out, "{mark} {}  {line}", start + i + 1).unwrap();
            }
        }
    }
    out
}
fn error(err: impl Into<SharedString>) {
    draft().update(|d| {
        d.error = Some(err.into());
        d.busy = false;
    });
}
pub(crate) fn submit() {
    let d = draft().get_untracked();
    if d.busy {
        return;
    }
    let root = current_project_root();
    if let Some(plan) = d.plan {
        if plan.rename.is_none() && plan.changes.len() == 1 && plan.changes[0].path == d.path {
            let c = &plan.changes[0];
            let change = state().with_untracked(|s| {
                let index = s.files.iter().position(|f| f.full_path == d.path)?;
                let f = &s.files[index];
                let before = f.content.clone()?;
                if before != d.source || !s.open_tabs.contains(&index) {
                    return None;
                }
                Some(lsp::PluginBuffer {
                    index,
                    path: d.path,
                    before,
                    after: c.after.clone().into(),
                    was_dirty: f.dirty,
                    after_dirty: true,
                    was_open: true,
                })
            });
            if !change.is_some_and(|c| lsp::apply_inspection(vec![c])) {
                error(nsh_core::t!("source.stale"));
                return;
            }
            crate::projects::local::<History>().set(History::default());
        } else if let Err(err) = apply_disk(&root, &plan, false) {
            error(err);
            return;
        } else {
            crate::projects::local::<History>().set(History(Some(plan)));
        }
        dismiss();
        return;
    }
    draft().update(|s| {
        s.busy = true;
        s.error = None;
    });
    let services = app_services();
    Query::Transform.schedule(
        move |_, _| {
            let mut plan = if let Some(action) = d.action {
                services
                    .lsp
                    .ark_refactor(&d.path, &d.source, d.range, action, &d.parameter)
            } else {
                services
                    .lsp
                    .preview_move(&d.path, &root.join(d.parameter.trim()))
            }
            .map_err(|e| e.to_string())?;
            if let Some(resource) = plan.resource.take() {
                plan.changes.push(
                    services
                        .project
                        .prepare_resource(&root, &resource)
                        .map_err(|e| e.to_string())?,
                );
            }
            Ok((preview(&root, &plan), plan))
        },
        |result| match result {
            Ok((display, plan)) => draft().update(|d| {
                d.preview = Some(display.into());
                d.plan = Some(Arc::new(plan));
                d.busy = false;
            }),
            Err(err) => error(err),
        },
    );
}
fn relocate(path: &Path, from: &Path, to: &Path) -> PathBuf {
    match path.strip_prefix(from) {
        Ok(rest) if rest.as_os_str().is_empty() => to.to_owned(),
        Ok(rest) => to.join(rest),
        Err(_) => path.to_owned(),
    }
}
fn apply_disk(root: &Path, plan: &SourcePlan, undo: bool) -> Result<(), String> {
    state().with_untracked(|s| check_plan(s, plan))?;
    let rename = plan
        .rename
        .as_ref()
        .map(|(a, b)| if undo { (b, a) } else { (a, b) });
    let paths = plan
        .changes
        .iter()
        .map(|c| c.path.clone())
        .collect::<Vec<_>>();
    if project::has_dirty_path(|path| {
        paths.iter().any(|p| p == path) || rename.is_some_and(|(from, _)| path.starts_with(from))
    }) {
        return Err(nsh_core::t!("source.dirty").to_string());
    }
    let services = app_services();
    services
        .project
        .apply_source_plan(root, plan, undo)
        .map_err(|e| e.to_string())?;
    if let Some((from, to)) = rename {
        state().update(|s| {
            for f in s.files.iter_mut().filter(|f| f.full_path.starts_with(from)) {
                let path = relocate(&f.full_path, from, to);
                s.navigation.rename(&f.full_path, &path);
                if let Some(text) = &f.content {
                    if let Err(err) = services.lsp.close_document(&f.full_path) {
                        log::warn!("LSP close after move: {err}");
                    }
                    if let Err(err) = services.lsp.open_document(&path, f.language, text) {
                        log::warn!("LSP open after move: {err}");
                    }
                }
                f.path = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/")
                    .into();
                f.display_name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
                    .into();
                f.full_path = path;
            }
            s.workspace_symbol_results
                .retain(|item| !item.file.starts_with(from));
        });
    }
    let paths = plan
        .changes
        .iter()
        .filter(|c| !undo || c.before.is_some())
        .map(|c| {
            if !undo && let Some((from, to)) = rename {
                return relocate(&c.path, from, to);
            }
            c.path.clone()
        })
        .collect::<Vec<_>>();
    project::files_written(&paths);
    Ok(())
}

fn check_plan(s: &IdeState, plan: &SourcePlan) -> Result<(), String> {
    let ends = plan
        .rename
        .iter()
        .flat_map(|(from, to)| [from.as_path(), to.as_path()]);
    check_writable(
        s,
        ends.chain(plan.changes.iter().map(|change| change.path.as_path())),
    )
}
pub(crate) fn can_undo() -> bool {
    crate::projects::local::<History>().with(|h| h.0.is_some())
}
pub(crate) fn undo() {
    if let Some(plan) = crate::projects::local::<History>().with_untracked(|h| h.0.clone()) {
        match apply_disk(&current_project_root(), &plan, true) {
            Ok(()) => crate::projects::local::<History>().set(History::default()),
            Err(err) => set_status_custom(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_deveco_core::source::SourceChange;

    #[component]
    fn ProtectedRefactor() -> impl IntoElement {
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        let root = Path::new("sample");
        let plain = root.join("Index.ets");
        let dependency = root.join("entry/oh_modules/pkg/Index.ets");
        let mut plan = SourcePlan {
            rename: Some((plain.clone(), dependency.clone())),
            ..Default::default()
        };
        for undo in [false, true] {
            assert!(
                apply_disk(root, &plan, undo)
                    .unwrap_err()
                    .contains("Read-only preview")
            );
        }
        plan.rename = Some((dependency.clone(), plain.clone()));
        assert!(state().with_untracked(|s| check_plan(s, &plan)).is_err());
        plan.rename = Some((plain, root.join("pages/Index.ets")));
        assert!(state().with_untracked(|s| check_plan(s, &plan)).is_ok());
        plan.changes.push(SourceChange {
            path: dependency,
            before: Some("before".into()),
            after: "after".into(),
        });
        assert!(state().with_untracked(|s| check_plan(s, &plan)).is_err());
        text("Protected refactor")
    }

    #[test]
    fn source_moves_and_undo_protect_both_paths_and_rewritten_dependencies() -> Result<(), String> {
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ProtectedRefactor,
        >()))
        .expect("Source refactor")
        .wait_for("Protected refactor")
    }
    #[test]
    fn source_preview_includes_rename_and_changed_lines_only() {
        let root = Path::new("sample");
        let from = root.join("Detail.ets");
        let to = root.join("pages/Detail.ets");
        let plan = SourcePlan {
            rename: Some((from, to)),
            changes: vec![SourceChange {
                path: root.join("Index.ets"),
                before: Some("one\ntwo\nthree".into()),
                after: "one\nnext\nthree".into(),
            }],
            ..Default::default()
        };
        let s = preview(root, &plan);
        assert!(s.contains("Detail.ets → pages"));
        assert!(s.contains("- 2  two"));
        assert!(s.contains("+ 2  next"));
        assert!(!s.contains("three"));
    }
}
