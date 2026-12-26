//! Per-workspace native editor state. Parsing, filesystem changes, compiler
//! discovery and native RPCs are delegated to the corresponding services.
use super::*;
use open_deveco_core::{
    CoreError, CoreResult, TextPosition, TextRange, WorkspaceEdit,
    cpp::{
        CMakeTarget, CppClassTemplate, Document, FileKind, Generate, IncludeHierarchyNode, Record,
        RefactorKind,
    },
};
use std::path::Path;

#[derive(Clone, Default)]
pub(crate) struct Session {
    pub dialog: Option<Dialog>,
    pub graph: Option<IncludeHierarchyNode>,
    pub incoming: bool,
    pub single: bool,
    collapsed_by_default: bool,
    exceptions: HashSet<Vec<usize>>,
    pub selected: Option<Vec<usize>>,
    pub error: String,
    pub busy: bool,
    generation: u64,
}

impl Session {
    pub(crate) fn collapsed(&self, path: &[usize]) -> bool {
        self.collapsed_by_default != self.exceptions.contains(path)
    }

    pub(crate) fn toggle(&mut self, path: &[usize]) {
        if !self.busy && !self.exceptions.remove(path) {
            self.exceptions.insert(path.to_vec());
        }
    }

    pub(crate) fn can_fold_all(&self, collapsed: bool) -> bool {
        !self.busy
            && self.graph.as_ref().is_some_and(|g| !g.children.is_empty())
            && (self.collapsed_by_default != collapsed || !self.exceptions.is_empty())
    }

    // Model all descendants, including branches not currently on screen,
    // without walking a potentially large graph just to fold the root.
    pub(crate) fn fold_all(&mut self, collapsed: bool) {
        self.collapsed_by_default = collapsed;
        self.exceptions.clear();
    }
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
    Refactor {
        kind: RefactorKind,
        buffer: Buffer,
        range: TextRange,
        name: String,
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
            let mut bp_syncs = Vec::new();
            state().update(|s| {
                for i in 0..s.files.len() {
                    let (dirty, has_content, full_path, language, old_content) = {
                        let file = &s.files[i];
                        (
                            file.dirty,
                            file.content.is_some(),
                            file.full_path.clone(),
                            file.language,
                            file.content.clone(),
                        )
                    };
                    if dirty || !has_content || !plan.file_edits.iter().any(|e| e.file == full_path)
                    {
                        continue;
                    }
                    match services.project.read_project_file(&full_path) {
                        Ok(text) => {
                            if let Err(e) =
                                services.lsp.change_document(&full_path, language, &text)
                            {
                                log::warn!("CMake reload: {e}");
                            }
                            if let Some(old) = old_content
                                && let Some(sync) = super::debug::migrate_breakpoints_on_edit(
                                    s, &full_path, &old, &text, false,
                                )
                            {
                                bp_syncs.push(sync);
                            }
                            s.files[i].content = Some(text.into());
                        }
                        Err(e) => log::warn!("CMake read: {e}"),
                    }
                }
            });
            super::debug::apply_breakpoint_edit_syncs(bp_syncs);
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
            let checked = if kind == Generate::CopyMove {
                Vec::new()
            } else {
                record
                    .fields
                    .iter()
                    .filter(|f| f.writable || kind != Generate::Setter)
                    .map(|f| f.name.clone())
                    .collect()
            };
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
                ResultView::Graph(graph, incoming) => show_graph(graph, incoming),
            }
        },
    );
}

pub(super) fn show_graph(graph: IncludeHierarchyNode, incoming: bool) {
    state().update(|s| {
        s.cpp.graph = Some(graph);
        s.cpp.incoming = incoming;
        s.cpp.fold_all(false);
        s.cpp.selected = None;
        s.open_tool(RightPanelTab::IncludeHierarchy);
    });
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
    if let Some(path) = read(|s| s.graph.as_ref().filter(|_| !s.busy).map(|g| g.path.clone())) {
        lookup(path, Task::Hierarchy(incoming));
    }
}
pub(crate) fn generate(kind: Generate) {
    generate_at(kind, cursor());
}
pub(crate) fn generate_at(kind: Generate, at: TextPosition) {
    if kind == Generate::NapiBinding {
        return napi_at(at);
    }
    if let Some((p, _)) = active_file_snapshot() {
        lookup(p, Task::Generate(kind, at));
    }
}

fn inventory(root: &Path) -> (Vec<PathBuf>, Vec<Buffer>) {
    state().with(|s| {
        let mut files = Vec::new();
        let mut buffers = Vec::new();
        for f in &s.files {
            if f.language != LanguageId::Cpp || !f.full_path.starts_with(root) {
                continue;
            }
            files.push(f.full_path.clone());
            if let Some(text) = &f.content {
                buffers.push((f.full_path.clone(), text.clone()));
            }
        }
        (files, buffers)
    })
}

fn root_for(path: &Path) -> Option<PathBuf> {
    workspace_folders()
        .into_iter()
        .filter(|r| path.starts_with(r))
        .max_by_key(|r| r.components().count())
}

fn selection_range() -> TextRange {
    crate::plugins::refactor_range().unwrap_or_else(|| {
        let at = cursor();
        TextRange { start: at, end: at }
    })
}

fn needs_refactor_name(kind: RefactorKind) -> bool {
    matches!(
        kind,
        RefactorKind::ExtractVariable | RefactorKind::ExtractDefine | RefactorKind::AddUsing
    )
}

pub(crate) fn refactor(kind: RefactorKind) {
    refactor_at(kind, selection_range());
}

pub(crate) fn refactor_at(kind: RefactorKind, range: TextRange) {
    let Some((path, content)) = active_file_snapshot() else {
        return;
    };
    if needs_refactor_name(kind) {
        show(Dialog::Refactor {
            kind,
            buffer: (path, content),
            range,
            name: String::new(),
        });
        return;
    }
    let Some(root) = root_for(&path) else {
        return fail(nsh_core::t!("refactor.stale"));
    };
    let original: Buffer = (path.clone(), content);
    let (files, buffers) = inventory(&root);
    let services = app_services();
    worker(
        move || {
            let lsp = services
                .lsp
                .cpp_language()
                .ok_or(CoreError::NotImplemented("C++"))?;
            let docs: Vec<_> = buffers.iter().map(doc).collect();
            lsp.refactor(&root, &path, &files, &docs, range, kind, "")
        },
        move |plan| {
            let originals = [original];
            let refs: Vec<&Buffer> = originals.iter().collect();
            apply(Ok(plan), &refs);
        },
    );
}

fn napi_at(at: TextPosition) {
    let Some((path, content)) = active_file_snapshot() else {
        return;
    };
    let Some(root) = root_for(&path) else {
        return fail(nsh_core::t!("refactor.stale"));
    };
    let original: Buffer = (path.clone(), content);
    let (files, buffers) = inventory(&root);
    let services = app_services();
    worker(
        move || {
            let lsp = services
                .lsp
                .cpp_language()
                .ok_or(CoreError::NotImplemented("C++"))?;
            let docs: Vec<_> = buffers.iter().map(doc).collect();
            lsp.napi_binding(&root, &path, &files, &docs, at)
        },
        move |plan| {
            let originals = [original];
            let refs: Vec<&Buffer> = originals.iter().collect();
            apply(Ok(plan), &refs);
        },
    );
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
                    !t.name.trim().is_empty()
                        && (!link
                            || !t.targets.is_empty()
                            || t.header_only
                            || t.kind == FileKind::Header)
                }
                Some(Dialog::Generate { checked, kind, .. }) => {
                    *kind == Generate::CopyMove || !checked.is_empty()
                }
                Some(Dialog::Insert { selected, .. }) => selected.is_some(),
                Some(Dialog::Refactor { name, .. }) => !name.trim().is_empty(),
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
        Some(Dialog::Refactor {
            kind,
            buffer,
            range,
            name,
        }) => {
            let Some(root) = root_for(&buffer.0) else {
                return fail(nsh_core::t!("refactor.stale"));
            };
            if let Some(lsp) = services.lsp.cpp_language() {
                let (files, buffers) = inventory(&root);
                let docs: Vec<_> = buffers.iter().map(doc).collect();
                let plan = lsp.refactor(&root, &buffer.0, &files, &docs, range, kind, &name);
                apply(plan, &[&buffer]);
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
pub(crate) const ACTIONS: [Generate; 6] = [
    Generate::Constructor,
    Generate::GetterSetter,
    Generate::Getter,
    Generate::Setter,
    Generate::CopyMove,
    Generate::NapiBinding,
];
pub(crate) fn generate_key(kind: Generate) -> &'static str {
    match kind {
        Generate::Constructor => "cpp.constructor",
        Generate::Getter => "cpp.getter",
        Generate::Setter => "cpp.setter",
        Generate::GetterSetter => "cpp.both",
        Generate::CopyMove => "cpp.copy_move",
        Generate::NapiBinding => "cpp.napi",
    }
}
pub(crate) const REFACTORS: [RefactorKind; 10] = [
    RefactorKind::DefineInline,
    RefactorKind::DefineOutline,
    RefactorKind::ExpandAuto,
    RefactorKind::ExtractVariable,
    RefactorKind::Inline,
    RefactorKind::ExtractDefine,
    RefactorKind::SwapIfBranches,
    RefactorKind::ConvertRawString,
    RefactorKind::AddUsing,
    RefactorKind::RemoveUsing,
];
pub(crate) fn refactor_key(kind: RefactorKind) -> &'static str {
    match kind {
        RefactorKind::DefineInline => "cpp.define_inline",
        RefactorKind::DefineOutline => "cpp.define_outline",
        RefactorKind::ExpandAuto => "cpp.expand_auto",
        RefactorKind::ExtractVariable => "cpp.extract_variable",
        RefactorKind::Inline => "cpp.inline",
        RefactorKind::ExtractDefine => "cpp.extract_define",
        RefactorKind::SwapIfBranches => "cpp.swap_branches",
        RefactorKind::ConvertRawString => "cpp.convert_raw_string",
        RefactorKind::AddUsing => "cpp.add_using",
        RefactorKind::RemoveUsing => "cpp.remove_using",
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
                    path: "Geometry.h".into(),
                    line: 0,
                    cycle: false,
                    children: vec![IncludeHierarchyNode {
                        path: "Point.h".into(),
                        line: 0,
                        cycle: true,
                        children: vec![],
                    }],
                }],
            })
        });
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(|| change(|s| s.busy = !s.busy))
                    .child(text("Busy")),
            )
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .child(crate::panels::cpp::panel()),
            )
    }

    #[test]
    fn cpp_tree_displays_a_cycle_as_a_leaf() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            NativeTree,
        >()))
        .unwrap();
        app.wait_for("Point.h  (Cyclic include)")?;
        assert_eq!(app.screen().count("label:Collapse")?, 2);
        assert!(!app.screen().enabled("id:cpp.expand")?);
        app.press("id:cpp.collapse")?;
        app.wait_for_gone("Geometry.h", Duration::from_secs(1))?;
        assert!(!app.screen().enabled("id:cpp.collapse")?);
        app.press("label:Expand")?;
        app.wait_for("Geometry.h")?;
        assert!(!app.screen().matches("Point.h  (Cyclic include)")?);
        app.press("id:cpp.expand")?;
        app.wait_for("Point.h  (Cyclic include)")?;
        app.press("Busy")?;
        for id in [
            "direction",
            "refresh",
            "single",
            "expand",
            "collapse",
            "close",
        ] {
            assert!(!app.screen().enabled(&format!("id:cpp.{id}"))?);
        }
        app.press("Busy")?;
        app.press("label:Close Import Hierarchy")?;
        for id in [
            "direction",
            "refresh",
            "single",
            "expand",
            "collapse",
            "close",
        ] {
            assert!(!app.screen().enabled(&format!("id:cpp.{id}"))?);
        }
        Ok(())
    }

    #[component]
    fn CppActionDialogs() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view()
            .w_full()
            .h_full()
            .child(crate::controls::primary_button("Refactor fixture", || {
                show(Dialog::Refactor {
                    kind: RefactorKind::ExtractVariable,
                    buffer: ("/demo/a.cpp".into(), "int x = 1;".into()),
                    range: TextRange::default(),
                    name: String::new(),
                });
            }))
            .child(crate::controls::primary_button("Copy move fixture", || {
                show(Dialog::Generate {
                    header: ("/demo/Point.h".into(), "class Point {};".into()),
                    source: None,
                    at: TextPosition::default(),
                    kind: Generate::CopyMove,
                    record: Record {
                        name: "Point".into(),
                        fields: vec![],
                    },
                    checked: vec![],
                });
            }))
            .child(text(|| if can_submit() { "ready" } else { "waiting" }))
            .child(when(visible, crate::modals::cpp::dialog))
    }

    #[test]
    fn cpp_refactor_dialog_validates_name_and_copy_move_needs_no_fields() -> Result<(), String> {
        let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            CppActionDialogs,
        >()))
        .unwrap();
        app.wait_for("Refactor fixture")?;
        app.press("Refactor fixture")?;
        app.wait_for("id:cpp.refactor.name")?;
        app.wait_for("waiting")?;
        assert!(!app.screen().enabled("id:cpp.ok")?);
        app.type_text("id:cpp.refactor.name", "scaled")?;
        app.wait_for("ready")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:cpp.dialog", Duration::from_secs(1))?;
        app.press("Copy move fixture")?;
        app.wait_for("Copy/Move Members")?;
        app.wait_for("ready")?;
        assert!(app.screen().enabled("id:cpp.ok")?);
        app.press_key("escape")?;
        app.wait_for_gone("id:cpp.dialog", Duration::from_secs(1))
    }
}
