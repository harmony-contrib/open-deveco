//! Per-workspace native editor state. Parsing, filesystem changes, compiler
//! discovery and native RPCs are delegated to the corresponding services.
use super::*;
use open_deveco_core::{
    CoreError, CoreResult, TextPosition, WorkspaceEdit,
    cpp::{
        CMakeTarget, CppClassTemplate, Document, FileKind, Generate, IncludeHierarchyNode, Record,
    },
};
use std::path::Path;

#[derive(Clone, Default)]
pub(crate) struct Session {
    pub dialog: Option<Dialog>,
    pub graph: Option<IncludeHierarchyNode>,
    pub incoming: bool,
    pub single: bool,
    pub collapsed: HashSet<Vec<usize>>,
    pub selected: Option<Vec<usize>>,
    pub error: String,
    pub busy: bool,
    generation: u64,
}

#[derive(Clone)]
pub(crate) enum Dialog {
    Create {
        root: PathBuf,
        t: CppClassTemplate,
        available: Vec<CMakeTarget>,
        link: bool,
    },
    Generate {
        header: Buffer,
        source: Option<Buffer>,
        at: TextPosition,
        kind: Generate,
        record: Record,
        checked: Vec<String>,
    },
    Insert {
        cmake: Buffer,
        at: TextPosition,
        choices: Vec<PathBuf>,
        selected: Option<usize>,
        search: String,
    },
}

pub(crate) type Buffer = (PathBuf, SharedString);
fn doc(b: &Buffer) -> Document<'_> {
    Document {
        path: &b.0,
        text: &b.1,
    }
}

pub(crate) fn read<T>(f: impl FnOnce(&Session) -> T) -> T {
    state().with(|s| f(&s.cpp))
}
pub(crate) fn change(f: impl FnOnce(&mut Session)) {
    state().update(|s| f(&mut s.cpp))
}
pub(crate) fn update(f: impl FnOnce(&mut Dialog)) {
    change(|s| {
        if !s.busy
            && let Some(d) = &mut s.dialog
        {
            s.error.clear();
            f(d);
        }
    });
}
pub(crate) fn visible() -> bool {
    read(|s| s.dialog.is_some())
}
pub(crate) fn close() {
    change(|s| {
        if !s.busy {
            s.dialog = None;
            s.error.clear()
        }
    });
}
pub(crate) fn is_cpp() -> bool {
    state().with(|s| {
        s.active_file_index
            .and_then(|i| s.files.get(i))
            .is_some_and(|f| f.language == LanguageId::Cpp)
    })
}
pub(crate) fn cmake() -> bool {
    state().with(|s| {
        s.active_file_index
            .and_then(|i| s.files.get(i))
            .is_some_and(|f| f.full_path.ends_with("CMakeLists.txt"))
    })
}
pub(crate) fn available() -> bool {
    is_cpp()
        || state().with(|s| {
            s.native_projects
                .iter()
                .any(|p| p.language == LanguageId::Cpp)
        })
}
fn cursor() -> TextPosition {
    let (line, column) = cursor_position();
    TextPosition { line, column }
}
fn fail(msg: impl ToString) {
    if visible() {
        change(|s| s.error = msg.to_string());
    } else {
        set_status_custom(msg.to_string());
    }
}

fn worker<T: Send + 'static>(
    run: impl FnOnce() -> CoreResult<T> + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    if read(|s| s.busy) {
        return;
    }
    change(|s| {
        s.busy = true;
        s.error.clear();
        s.generation = s.generation.wrapping_add(1);
    });
    let gen_id = read(|s| s.generation);
    let project = current_project_root();
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let value = blocking(run).await;
            if current_project_root() != project || read(|s| s.generation != gen_id || !s.busy) {
                return;
            }
            change(|s| s.busy = false);
            match value {
                Ok(Ok(value)) => done(value),
                Ok(Err(e)) => fail(e),
                Err(e) => fail(e),
            }
        })
    });
}

pub(crate) fn reset(s: &mut IdeState) {
    s.cpp = Session {
        generation: s.cpp.generation.wrapping_add(1),
        ..Default::default()
    };
}

pub(crate) fn new_file(kind: FileKind, tree_dir: Option<&str>) {
    let (project, mut directory, _) = match scaffold::context(tree_dir) {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    if tree_dir.is_none()
        && !is_cpp()
        && !cmake()
        && let Some(dir) = state().with(|s| {
            s.files
                .iter()
                .find(|f| f.full_path.ends_with("CMakeLists.txt"))
                .and_then(|f| f.full_path.parent())
                .map(Path::to_owned)
        })
    {
        directory = dir;
    }
    let service = app_services().cpp;
    let root = project.root;
    worker(
        move || {
            let targets = service
                .cpp_assistant()
                .ok_or(CoreError::NotImplemented("C++"))?
                .targets(&root, &directory)?;
            let link = targets.len() == 1;
            let t = CppClassTemplate {
                directory,
                name: String::new(),
                namespace: String::new(),
                kind,
                source: "cpp".into(),
                header: "h".into(),
                pragma_once: false,
                header_only: false,
                targets: if link { targets.clone() } else { vec![] },
            };
            Ok(Dialog::Create {
                root,
                t,
                available: targets,
                link,
            })
        },
        show,
    );
}

fn show(dialog: Dialog) {
    change(|s| s.dialog = Some(dialog));
}

fn create(root: PathBuf, mut t: CppClassTemplate, link: bool) {
    if !link || t.kind == FileKind::Header || t.header_only {
        t.targets.clear();
    }
    if state().with(|s| {
        s.files.iter().any(|f| {
            f.dirty
                && t.targets
                    .iter()
                    .any(|target| target.manifest == f.full_path)
        })
    }) {
        return fail(nsh_core::t!("scaffold.save_first"));
    }
    if !workspace_folders().contains(&root) {
        return fail(nsh_core::t!("refactor.stale"));
    }
    let service = app_services().cpp;
    worker(
        move || {
            service
                .cpp_assistant()
                .ok_or(CoreError::NotImplemented("C++"))?
                .create(&root, &t)
        },
        |plan| {
            close();
            let services = app_services();
            state().update(|s| {
                for file in &mut s.files {
                    if file.dirty
                        || file.content.is_none()
                        || !plan.file_edits.iter().any(|e| e.file == file.full_path)
                    {
                        continue;
                    }
                    match services.project.read_project_file(&file.full_path) {
                        Ok(text) => {
                            if let Err(e) =
                                services
                                    .lsp
                                    .change_document(&file.full_path, file.language, &text)
                            {
                                log::warn!("CMake reload: {e}");
                            }
                            file.content = Some(text.into());
                        }
                        Err(e) => log::warn!("CMake read: {e}"),
                    }
                }
            });
            refresh_workspace_tree();
            if let Some(first) = plan.file_edits.first() {
                open_tab_by_path(&first.file);
                locate_active_file();
            }
        },
    );
}

enum Task {
    Switch,
    Hierarchy(bool),
    Generate(Generate, TextPosition),
}
fn lookup(path: PathBuf, task: Task) {
    let Some(root) = workspace_folders()
        .into_iter()
        .filter(|r| path.starts_with(r))
        .max_by_key(|r| r.components().count())
    else {
        return;
    };
    let (files, buffers) = state().with(|s| {
        let mut files = vec![];
        let mut buffers = vec![];
        for f in &s.files {
            if f.language != LanguageId::Cpp || !f.full_path.starts_with(&root) {
                continue;
            }
            files.push(f.full_path.clone());
            if let Some(text) = &f.content {
                buffers.push((f.full_path.clone(), text.clone()));
            }
        }
        (files, buffers)
    });
    enum ResultView {
        Open(Option<PathBuf>),
        Graph(IncludeHierarchyNode, bool),
        Dialog(Box<Dialog>),
    }
    let services = app_services();
    let original = active_file_snapshot();
    worker(
        move || {
            let lsp = services
                .lsp
                .cpp_language()
                .ok_or(CoreError::NotImplemented("C++"))?;
            let docs: Vec<_> = buffers.iter().map(doc).collect();
            if let Task::Hierarchy(incoming) = task {
                return Ok(ResultView::Graph(
                    lsp.include_hierarchy(&root, &path, &files, &docs, incoming)?,
                    incoming,
                ));
            }
            let pair = lsp.counterpart(&root, &path, &files, &docs)?;
            let Task::Generate(kind, mut at) = task else {
                return Ok(ResultView::Open(pair));
            };
            let get = |p: PathBuf| -> CoreResult<Buffer> {
                if let Some(b) = buffers.iter().find(|(file, _)| *file == p) {
                    return Ok(b.clone());
                }
                let text = services.project.read_project_file(&p)?;
                Ok((p, text.into()))
            };
            let current = get(path)?;
            let other = pair.map(get).transpose()?;
            let ext = current
                .0
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let (header, source) = if matches!(ext.as_str(), "h" | "hpp" | "hh" | "hxx" | "inl") {
                (current, other)
            } else {
                let Some(header) = other else {
                    return Ok(ResultView::Open(None));
                };
                at = TextPosition::default();
                (header, Some(current))
            };
            let record = lsp.record(doc(&header), at)?;
            let checked = record
                .fields
                .iter()
                .filter(|f| f.writable || kind != Generate::Setter)
                .map(|f| f.name.clone())
                .collect();
            Ok(ResultView::Dialog(Box::new(Dialog::Generate {
                header,
                source,
                at,
                kind,
                record,
                checked,
            })))
        },
        move |view| {
            if !matches!(view, ResultView::Graph(..)) && original != active_file_snapshot() {
                return fail(nsh_core::t!("refactor.stale"));
            }
            match view {
                ResultView::Open(Some(p)) => open_tab_by_path(&p),
                ResultView::Open(None) => fail(nsh_core::t!("cpp.no_pair")),
                ResultView::Dialog(d) => show(*d),
                ResultView::Graph(graph, incoming) => state().update(|s| {
                    s.cpp.graph = Some(graph);
                    s.cpp.incoming = incoming;
                    s.cpp.collapsed.clear();
                    s.cpp.selected = None;
                    s.active_right_tab = RightPanelTab::Hierarchy;
                    s.show_right_panel = true;
                }),
            }
        },
    );
}
pub(crate) fn switch() {
    if let Some((p, _)) = active_file_snapshot() {
        lookup(p, Task::Switch);
    }
}
pub(crate) fn hierarchy() {
    if let Some((p, _)) = active_file_snapshot() {
        lookup(p, Task::Hierarchy(true));
    }
}
pub(crate) fn redraw(incoming: bool) {
    if let Some(path) = read(|s| s.graph.as_ref().map(|g| g.path.clone())) {
        lookup(path, Task::Hierarchy(incoming));
    }
}
pub(crate) fn generate(kind: Generate) {
    generate_at(kind, cursor());
}
pub(crate) fn generate_at(kind: Generate, at: TextPosition) {
    if let Some((p, _)) = active_file_snapshot() {
        lookup(p, Task::Generate(kind, at));
    }
}

pub(crate) fn insert() {
    insert_at(cursor());
}
pub(crate) fn insert_at(at: TextPosition) {
    let Some(cmake) = active_file_snapshot() else {
        return;
    };
    let Some(base) = cmake.0.parent() else { return };
    let choices = state().with(|s| {
        s.files
            .iter()
            .filter(|f| f.language == LanguageId::Cpp && f.full_path.starts_with(base))
            .map(|f| f.full_path.clone())
            .collect()
    });
    show(Dialog::Insert {
        cmake,
        at,
        choices,
        search: String::new(),
        selected: None,
    });
}

fn apply(plan: CoreResult<WorkspaceEdit>, originals: &[&Buffer]) {
    let plan = match plan {
        Ok(plan) => plan,
        Err(e) => return fail(e),
    };
    let services = app_services();
    for original in originals {
        let path = &original.0;
        let Some(idx) = state().with(|s| s.files.iter().position(|f| &f.full_path == path)) else {
            return fail(nsh_core::t!("refactor.stale"));
        };
        select_file(idx);
        if active_file_snapshot().as_ref() != Some(*original) {
            return fail(nsh_core::t!("refactor.stale"));
        }
    }
    match apply_workspace_edit(&services, plan, "C++") {
        Ok(_) => {
            close();
            open_tab_by_path(&originals[0].0);
        }
        Err(e) => fail(e),
    }
}

pub(crate) fn can_submit() -> bool {
    read(|s| {
        !s.busy
            && match &s.dialog {
                Some(Dialog::Create { t, link, .. }) => {
                    !t.name.is_empty()
                        && (!link
                            || !t.targets.is_empty()
                            || t.header_only
                            || t.kind == FileKind::Header)
                }
                Some(Dialog::Generate { checked, .. }) => !checked.is_empty(),
                Some(Dialog::Insert { selected, .. }) => selected.is_some(),
                None => false,
            }
    })
}

pub(crate) fn submit() {
    if !can_submit() {
        return;
    }
    let services = app_services();
    match read(|s| s.dialog.clone()) {
        Some(Dialog::Create { root, t, link, .. }) => create(root, t, link),
        Some(Dialog::Generate {
            header,
            source,
            kind,
            checked,
            at,
            ..
        }) => {
            if let Some(lsp) = services.lsp.cpp_language() {
                let plan = lsp.generate(doc(&header), source.as_ref().map(doc), at, kind, &checked);
                let originals = std::iter::once(&header)
                    .chain(source.as_ref())
                    .collect::<Vec<_>>();
                apply(plan, &originals);
            }
        }
        Some(Dialog::Insert {
            cmake,
            at,
            choices,
            selected: Some(index),
            ..
        }) => {
            if let Some(cpp) = services.cpp.cpp_assistant()
                && let Some(source) = choices.get(index)
            {
                apply(cpp.insert_path(&cmake.0, source, at), &[&cmake]);
            }
        }
        _ => {}
    }
}

pub(crate) const CREATE: [(&str, FileKind); 3] = [
    ("cpp.class", FileKind::Class),
    ("cpp.source", FileKind::Source),
    ("cpp.header", FileKind::Header),
];
pub(crate) const ACTIONS: [Generate; 4] = [
    Generate::Constructor,
    Generate::GetterSetter,
    Generate::Getter,
    Generate::Setter,
];
pub(crate) fn generate_key(kind: Generate) -> &'static str {
    match kind {
        Generate::Constructor => "cpp.constructor",
        Generate::Getter => "cpp.getter",
        Generate::Setter => "cpp.setter",
        Generate::GetterSetter => "cpp.both",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn NativeDialogs() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view()
            .w_full()
            .h_full()
            .child(crate::controls::primary_button("Class fixture", || {
                let target = CMakeTarget {
                    manifest: "/demo/cpp/CMakeLists.txt".into(),
                    name: "entry".into(),
                    line: 4,
                };
                show(Dialog::Create {
                    root: "/demo".into(),
                    t: CppClassTemplate {
                        directory: "/demo/cpp".into(),
                        name: String::new(),
                        namespace: String::new(),
                        kind: FileKind::Class,
                        source: "cpp".into(),
                        header: "h".into(),
                        pragma_once: false,
                        header_only: false,
                        targets: vec![target.clone()],
                    },
                    available: vec![target],
                    link: true,
                });
            }))
            .child(text(|| if can_submit() { "ready" } else { "waiting" }))
            .child(when(visible, crate::modals::cpp::dialog))
    }

    #[test]
    fn cpp_class_target_and_name_gate_creation_and_escape_closes() -> Result<(), String> {
        let mut engine =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<NativeDialogs>());
        engine.viewport = nsh_engine::Size::new(px(920.), px(720.));
        let mut app = Headless::start(engine).unwrap();
        app.wait_for("Class fixture")?;
        app.press("Class fixture")?;
        app.wait_for("id:cpp.name")?;
        app.wait_for("waiting")?;
        app.type_text("id:cpp.name", "Vertex")?;
        app.type_text("id:cpp.namespace", "geometry")?;
        app.wait_for("ready")?;
        app.press("entry   cpp/CMakeLists.txt:4")?;
        app.wait_for("waiting")?;
        app.press("Create header only")?;
        app.wait_for("ready")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:cpp.dialog", Duration::from_secs(1))
    }

    #[component]
    fn NativeTree() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        change(|s| {
            s.graph = Some(IncludeHierarchyNode {
                path: "Point.cpp".into(),
                line: 0,
                cycle: false,
                children: vec![IncludeHierarchyNode {
                    path: "Point.h".into(),
                    line: 0,
                    cycle: true,
                    children: vec![],
                }],
            })
        });
        crate::panels::cpp::panel()
    }

    #[test]
    fn cpp_tree_displays_a_cycle_as_a_leaf() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            NativeTree,
        >()))
        .unwrap();
        app.wait_for("Point.h  (Cyclic include)")?;
        app.wait_for("id:cpp.direction")
    }
}
