//! Editor source actions. All analysis runs behind the service interfaces.
//! Applying a preview is explicit; regular code edits remain unsaved buffers.
pub(crate) mod navigation;
pub(crate) mod reference;
use super::*;
use ArkAction::*;
use open_deveco_core::{
    TextPosition, TextRange,
    source::{ArkAction, RefactorOption, ResourceSpec, SourcePlan},
};
use requests::Query;
use std::{fmt::Write, path::Path, sync::Arc};

pub(crate) const REFACTOR: &[(ArkAction, &str, &str)] = &[
    (Inline, "refactor_tools.inline", ""),
    (SafeDelete, "refactor_tools.delete", ""),
    (ChangeSignature, "refactor_tools.signature", ""),
    (MoveSymbol, "refactor_tools.move_symbol", ""),
    (Surround, "refactor_tools.surround", ""),
    (Variable, "source.variable", "value"),
    (Constant, "source.constant", "constant"),
    (Method, "source.method", "extracted"),
    (Interface, "source.interface", "NewInterface"),
    (TypeAlias, "source.alias", "NewType"),
    (Builder, "source.builder", "buildContent"),
    (Component, "source.component", "ContentView"),
    (WrapWith, "source.wrap_with", ""),
    (RemoveWrap, "source.remove_wrap", ""),
    (ArkTsDoc, "source.arkts_doc", ""),
    (
        IntroduceParameterObject,
        "source.introduce_parameter",
        "params",
    ),
    (ApplyCodeStyle, "source.code_style", ""),
    (Resource, "source.resource", "label"),
];

pub(crate) const RESOURCE_KINDS: [&str; 3] = ["string", "color", "float"];
pub(crate) const RESOURCE_QUALIFIERS: [&str; 5] = ["base", "dark", "light", "en_US", "zh_CN"];
pub(crate) const GENERATE: &[(ArkAction, &str, &str)] = &[
    (Constructor, "source.constructor", ""),
    (Getter, "source.getter", ""),
    (Setter, "source.setter", ""),
    (Accessors, "source.accessors", ""),
    (Override, "refactor_tools.override", ""),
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
    pub to_directory: bool,
    directory_request: Option<Arc<()>>,
    pub search_references: bool,
    pub open_after: bool,
    pub preview: Option<SharedString>,
    pub error: Option<SharedString>,
    pub busy: bool,
    path: PathBuf,
    source: SharedString,
    range: TextRange,
    pub action: Option<ArkAction>,
    pub resource_kind: String,
    pub resource_qualifier: String,
    pub choices: Vec<RefactorOption>,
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
    start_with(action, false)
}
pub(crate) fn override_or_open() {
    start_with(Override, true)
}
fn detect_resource_kind(source: &str, range: TextRange) -> String {
    let Ok(bytes) = TextRange::byte_ranges(source, [range]) else {
        return "string".into();
    };
    let raw = source[bytes[0].clone()]
        .trim()
        .trim_matches(['\'', '"', '`']);
    if raw.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
    }) {
        "color".into()
    } else if raw.parse::<f64>().is_ok() {
        "float".into()
    } else {
        "string".into()
    }
}

fn start_with(action: ArkAction, open_fallback: bool) {
    let Some((path, source)) = active_file_snapshot().filter(|(p, _)| editable_script(p)) else {
        return;
    };
    let Some(&(_, title, param)) = REFACTOR.iter().chain(GENERATE).find(|e| e.0 == action) else {
        return;
    };
    close();
    let range = selection();
    let resource_kind = if action == Resource {
        detect_resource_kind(&source, range)
    } else {
        String::new()
    };
    draft().set(Draft {
        title,
        parameter: param.into(),
        needs_input: !param.is_empty(),
        path,
        source,
        range,
        action: Some(action),
        resource_kind,
        resource_qualifier: "base".into(),
        ..Default::default()
    });
    if matches!(
        action,
        Override | Surround | WrapWith | ChangeSignature | MoveSymbol
    ) {
        load_choices(action, open_fallback);
    } else if param.is_empty() {
        submit();
    }
}

pub(crate) fn set_resource_kind(kind: &str) {
    draft().update(|d| d.resource_kind = kind.to_owned());
}

pub(crate) fn set_resource_qualifier(qualifier: &str) {
    draft().update(|d| d.resource_qualifier = qualifier.to_owned());
}

fn load_choices(action: ArkAction, open_fallback: bool) {
    let services = app_services();
    let d = draft().get_untracked();
    draft().update(|d| {
        d.busy = true;
        if action == Override {
            d.title = "refactor_tools.members";
        }
    });
    Query::Transform.schedule(
        move |_, _| {
            services
                .lsp
                .refactor_options(&d.path, &d.source, d.range, action)
                .map_err(|e| e.to_string())
        },
        move |result| match result {
            Ok(items) if open_fallback && items.is_empty() => {
                close();
                open_project_dialog();
            }
            Ok(items) if items.is_empty() => error(nsh_core::t!("source.nothing_here")),
            Ok(items) => draft().update(|d| {
                d.busy = false;
                d.parameter = items[0].key.clone();
                d.needs_input = matches!(action, ChangeSignature | MoveSymbol);
                d.choices = items;
            }),
            Err(err) => error(err),
        },
    );
}

pub(crate) fn submit_disabled(d: &Draft) -> bool {
    d.busy
        || (d.needs_input
            || matches!(
                d.action,
                Some(Override | Surround | ChangeSignature | MoveSymbol)
            ))
            && d.parameter.trim().is_empty()
}

pub(crate) fn move_active() {
    if let Some((path, _)) = active_file_snapshot() {
        move_to_directory(path, None);
    }
}
pub(crate) fn relocatable(path: &Path) -> bool {
    script(path)
        || matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("h" | "hh" | "hpp" | "hxx" | "inl" | "cc" | "cpp" | "cxx" | "c")
        )
        || path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|kind| kind == "media" || kind == "profile")
            && path
                .ancestors()
                .nth(3)
                .and_then(Path::file_name)
                .is_some_and(|d| d == "resources")
}

pub(crate) fn move_to_directory(path: PathBuf, to: Option<PathBuf>) {
    start_move(path, to, true);
}
pub(crate) fn move_entry(path: PathBuf, to: Option<PathBuf>) {
    start_move(path, to, false);
}
fn start_move(path: PathBuf, to: Option<PathBuf>, directory: bool) {
    if let Err(msg) = state()
        .with_untracked(|s| check_writable(s, std::iter::once(path.as_path()).chain(to.as_deref())))
    {
        set_status_custom(msg);
        return;
    }
    close();
    let target = to.as_ref().unwrap_or(&path);
    let parameter = if directory {
        target.parent().unwrap_or(target)
    } else {
        target
            .strip_prefix(current_project_root())
            .unwrap_or(target)
    }
    .to_string_lossy()
    .into_owned();
    draft().set(Draft {
        title: "source.move",
        to_directory: directory,
        search_references: true,
        open_after: false,
        path,
        parameter,
        needs_input: true,
        ..Default::default()
    });
    if to.is_some() {
        submit();
    }
}
pub(crate) fn update_references(enabled: bool) {
    let old = draft().with_untracked(|d| d.parameter.clone());
    edit(old);
    draft().update(|d| d.search_references = enabled);
}
pub(crate) fn select_directory() {
    let pending = Arc::new(());
    let initial = draft().with_untracked(|d| d.parameter.clone());
    let root = current_project_root();
    let mut dialog = nsh_core::file_dialog::OpenDialog::folders()
        .title(nsh_core::t!("project_details.choose_directory"));
    if let Some(folder) = app_services().project.picker_directory(&initial) {
        dialog = dialog.directory(folder);
    }
    let owner = draft();
    owner.update(|d| d.directory_request = Some(pending.clone()));
    spawn(async move {
        let selected = pick_paths(dialog).await;
        if current_project_root() != root
            || !owner.with_untracked(|d| {
                d.directory_request
                    .as_ref()
                    .is_some_and(|token| Arc::ptr_eq(token, &pending))
            })
        {
            return;
        }
        owner.update(|d| d.directory_request = None);
        match selected {
            Ok(Some(paths)) => {
                if let Some(path) = paths.first() {
                    edit(path.to_string_lossy().into_owned());
                }
            }
            Ok(None) => {}
            Err(err) => error(err.to_string()),
        }
    });
}

/// Resolve candidates from the scanner snapshot. Do not walk the disk or
/// offer external libraries, secondary roots or descendants of the source.
pub(crate) fn directory_options(browse: bool) -> Vec<PathBuf> {
    let (from, prefix) = draft().with(|d| (d.path.clone(), d.parameter.trim().to_owned()));
    let root = current_project_root();
    let wanted = root.join(&prefix);
    let multi = workspace_folders().len() > 1;
    let mut result = Vec::new();
    if browse || prefix.is_empty() {
        result.push(root.clone());
    }
    state().with_untracked(|s| {
        for node in s.tree_nodes.iter().filter(|n| n.is_dir) {
            let id = if multi {
                let Some(path) = node.id.strip_prefix("0/") else {
                    continue;
                };
                path
            } else {
                node.id.as_str()
            };
            if id.is_empty() || tree_view::external(id) {
                continue;
            }
            let dir = root.join(id);
            if dir.starts_with(&from) || blocked(s, &dir) {
                continue;
            }
            if !browse
                && (dir == wanted
                    || !dir
                        .as_os_str()
                        .as_encoded_bytes()
                        .starts_with(wanted.as_os_str().as_encoded_bytes()))
            {
                continue;
            }
            result.push(dir);
            if result.len() >= 80 {
                break;
            }
        }
    });
    result
}
pub(crate) fn move_label() -> String {
    draft().with(|d| open_deveco_core::path::display_path(&d.path))
}

pub(crate) fn edit(value: String) {
    Query::Transform.cancel();
    draft().update(|d| {
        d.directory_request = None;
        d.parameter = value;
        d.error = None;
        d.preview = None;
        d.plan = None;
        d.busy = false;
    });
}
#[allow(dead_code)]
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
    if submit_disabled(&d) {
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
                    disk: false,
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
            if d.open_after
                && let Some((_, to)) = &plan.rename
                && search_file_index(to).is_some()
            {
                open_tab_by_path(to);
            }
            crate::projects::local::<History>().set(History(Some(plan)));
        }
        dismiss();
        return;
    }
    let title_key = d.title;
    draft().update(|s| {
        s.busy = true;
        s.error = None;
    });
    let services = app_services();
    Query::Transform.schedule(
        move |_, _| {
            let mut plan = if let Some(action) = d.action {
                if action == Resource {
                    services.lsp.create_resource(
                        &d.path,
                        &d.source,
                        d.range,
                        &ResourceSpec {
                            name: d.parameter.trim().to_owned(),
                            kind: d.resource_kind.clone(),
                            qualifier: d.resource_qualifier.clone(),
                        },
                    )
                } else {
                    services
                        .lsp
                        .ark_refactor(&d.path, &d.source, d.range, action, &d.parameter)
                }
            } else {
                let mut destination = root.join(d.parameter.trim());
                if d.to_directory {
                    let file = d
                        .path
                        .file_name()
                        .ok_or_else(|| nsh_core::t!("project_details.self_move"))?;
                    destination.push(file);
                }
                services
                    .lsp
                    .preview_move(&d.path, &destination)
                    .map(|mut plan| {
                        if !d.search_references {
                            plan.changes.clear();
                        }
                        plan
                    })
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
            Ok(plan)
        },
        move |result| match result {
            Ok(plan) => {
                open_refactor_preview_source(crate::i18n::tr(title_key)().to_string(), plan);
                close();
            }
            Err(err) => error(err),
        },
    );
}
/// Apply the selected changes from the Refactoring Preview workbench.
pub(crate) fn apply_preview_plan(plan: SourcePlan, _title: &str) -> Result<usize, String> {
    let root = current_project_root();
    let count = plan.changes.len();
    if plan.rename.is_none() && plan.changes.len() == 1 {
        let change = plan.changes[0].clone();
        let path = change.path.clone();
        let buffer = state().with_untracked(|s| {
            let index = s.files.iter().position(|f| f.full_path == path)?;
            let f = &s.files[index];
            let before = f.content.clone()?;
            if !s.open_tabs.contains(&index)
                || before.as_str() != change.before.as_deref().unwrap_or_default()
            {
                return None;
            }
            Some(lsp::PluginBuffer {
                index,
                path: path.clone(),
                before,
                after: change.after.clone().into(),
                was_dirty: f.dirty,
                after_dirty: true,
                was_open: true,
                disk: false,
            })
        });
        if let Some(buffer) = buffer {
            if !lsp::apply_inspection(vec![buffer]) {
                return Err(nsh_core::t!("source.stale").to_string());
            }
            crate::projects::local::<History>().set(History::default());
            return Ok(count);
        }
    }
    apply_disk(&root, &plan, false)?;
    crate::projects::local::<History>().set(History(Some(Arc::new(plan))));
    Ok(count)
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
        super::navigation::flush();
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
    if let Some((_, to)) = rename {
        set_status_custom(nsh_core::t!(
            "project_details.moved",
            path = to.strip_prefix(root).unwrap_or(to).display().to_string()
        ));
    }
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
    fn resource_kind_detection_covers_string_color_and_float() {
        let range = |text: &str| TextRange {
            start: TextPosition::default(),
            end: TextPosition {
                line: 0,
                column: text.encode_utf16().count() as u32,
            },
        };
        assert_eq!(
            detect_resource_kind("'#FF8800'", range("'#FF8800'")),
            "color"
        );
        assert_eq!(detect_resource_kind("'hello'", range("'hello'")), "string");
        assert_eq!(detect_resource_kind("12.5", range("12.5")), "float");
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
