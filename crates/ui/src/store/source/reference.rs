use super::*;
use open_deveco_core::{
    LanguageBuildRequest,
    source::{ApiEntry, DocExport, DocFormat},
};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Default)]
pub(crate) struct Reference {
    pub query: String,
    pub items: Arc<Vec<ApiEntry>>,
    pub selection: usize,
    pub focus: u64,
    pub back: Vec<usize>,
    pub forward: Vec<usize>,
    pub api: Option<u32>,
    pub unavailable: bool,
    pub error: Option<String>,
    pub busy: bool,
}
pub(crate) fn browser() -> Signal<Reference> {
    crate::projects::local::<Reference>()
}
const TAB: RightPanelTab = RightPanelTab::ApiReference;

pub(crate) fn window_open() -> bool {
    TAB.visible() && dock::Tool::Right(TAB).mode() == dock::Mode::Window
}

pub(crate) fn dismiss_window() {
    if window_open() {
        select_right_stripe_tab(TAB);
        crate::projects::after_render(|| {
            if let Some((_, editor)) = crate::editor::editing::target().api() {
                editor.focus();
            }
        });
    }
}

pub(crate) fn open() {
    if window_open() {
        browser().update(|s| s.focus = s.focus.wrapping_add(1));
    } else {
        open_selection();
    }
}

pub(crate) fn open_selection() {
    let query = active_file_snapshot()
        .and_then(|(_, text)| {
            let range = selection();
            let bytes = TextRange::byte_ranges(&text, [range]).ok()?;
            let span = &bytes[0];
            if span.is_empty() {
                let boundary = |c: char| !c.is_alphanumeric() && c != '_';
                let start = text[..span.start].trim_end_matches(|c| !boundary(c)).len();
                let end = span.start
                    + text[span.start..]
                        .find(boundary)
                        .unwrap_or(text.len() - span.start);
                Some(text[start..end].into())
            } else {
                Some(text[span.clone()].to_owned())
            }
        })
        .unwrap_or_default();
    open_query(query);
}

pub(crate) fn open_query(query: String) {
    if !window_open() {
        dock::Tool::Right(TAB).set_mode(dock::Mode::Window);
    }
    browser().update(|s| {
        s.focus = s.focus.wrapping_add(1);
        s.query = query;
    });
}

/// Requery a mounted browser when a different product or SDK is selected,
/// including after installing declarations into the same SDK location.
pub(crate) fn watch() {
    sdk::load_sdk_config(false);
    let target = computed(|| (sdk::reference_sdk(), show_settings_modal()));
    let query = computed(|| browser().with(|s| s.query.clone()));
    effect(move || {
        let ((root, api), settings) = target.get();
        let text = query.get();
        if !settings {
            untracked(|| search(text, root, api));
        }
    });
}

fn search(query: String, root: Option<PathBuf>, api: Option<u32>) {
    browser().update(|s| {
        s.busy = true;
        s.error = None;
        s.unavailable = false;
        s.api = api;
    });
    let lsp = app_services().lsp;
    Query::Api.schedule(
        move |_, _| {
            lsp.api_reference_for(&query, root.as_deref(), api)
                .map_err(|e| e.to_string())
        },
        |result| {
            browser().update(|s| {
                s.busy = false;
                s.selection = 0;
                s.back.clear();
                s.forward.clear();
                s.items = Arc::default();
                match result {
                    Ok(Some(items)) => s.items = Arc::new(items),
                    Ok(None) => s.unavailable = true,
                    Err(err) => s.error = Some(err),
                }
            })
        },
    );
}

impl Reference {
    pub(crate) fn select(&mut self, i: usize) {
        if i != self.selection && i < self.items.len() {
            self.back.push(self.selection);
            self.selection = i;
            self.forward.clear();
        }
    }

    pub(crate) fn navigate(&mut self, back: bool) {
        let (from, to) = if back {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
        if let Some(i) = from.pop() {
            to.push(self.selection);
            self.selection = i;
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct ExportForm {
    pub visible: bool,
    pub modules: Vec<(String, PathBuf)>,
    pub current: Option<PathBuf>,
    pub scope: PathBuf,
    pub output: String,
    pub excludes: String,
    pub format: Option<DocFormat>,
    pub show_result: bool,
    pub error: Option<String>,
    pub cancel: Option<Arc<AtomicBool>>,
}
pub(crate) fn form() -> Signal<ExportForm> {
    crate::projects::local::<ExportForm>()
}
pub(super) fn reset() {
    Query::Api.cancel();
    Query::Documentation.cancel();
    browser().set(Reference::default());
    close();
}
pub(crate) fn close() {
    if let Some(token) = form().with_untracked(|f| f.cancel.clone()) {
        token.store(true, Ordering::Release);
    }
    Query::Documentation.cancel();
    form().set(ExportForm::default());
}
pub(crate) fn open_export() {
    if form().with_untracked(|f| f.visible) {
        return;
    }
    let modules = state().with_untracked(|s| {
        s.project
            .modules
            .iter()
            .map(|m| (m.name.clone(), m.root.clone()))
            .collect()
    });
    let current = active_file_snapshot().map(|(p, _)| p).filter(|p| script(p));
    form().set(ExportForm {
        visible: true,
        modules,
        current,
        output: "build/arktsdoc".into(),
        show_result: true,
        ..Default::default()
    });
}
pub(crate) fn browse() {
    spawn(async move {
        match pick_paths(
            nsh_core::file_dialog::OpenDialog::folders().title(nsh_core::t!("source.output")),
        )
        .await
        {
            Ok(Some(paths)) => {
                if let Some(folder) = paths.first() {
                    form().update(|f| f.output = folder.to_string_lossy().into_owned());
                }
            }
            Ok(None) => {}
            Err(err) => form().update(|f| f.error = Some(err.to_string())),
        }
    });
}
pub(crate) fn generate() {
    let draft = form().get_untracked();
    if draft.cancel.is_some() {
        return;
    }
    let root = current_project_root();
    let toolchain = current_toolchain();
    let lsp = app_services().lsp;
    let cancel = Arc::new(AtomicBool::new(false));
    form().update(|f| {
        f.cancel = Some(cancel.clone());
        f.error = None;
    });
    let request = DocExport {
        input: draft.scope,
        output: draft.output.trim().into(),
        excludes: draft
            .excludes
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect(),
        format: draft.format.unwrap_or(DocFormat::ArkTsDoc),
    };
    Query::Documentation.schedule(
        move |_, _| {
            let mut output = String::new();
            lsp.export_docs(
                &request,
                &mut LanguageBuildRequest {
                    root: &root,
                    toolchain: &toolchain,
                    cancel: &cancel,
                    output: &mut |line| output = line,
                },
            )
            .map_err(|err| format!("{err}\n{output}"))
        },
        move |result| match result {
            Ok(report) => {
                if let Some(artifact) = report.artifacts.first() {
                    set_status_custom(artifact.display().to_string());
                    if draft.show_result {
                        drop(nsh_core::element::open_path(artifact));
                    }
                }
                form().set(ExportForm::default());
            }
            Err(err) => form().update(|f| {
                f.cancel = None;
                f.error = Some(err);
            }),
        },
    );
}
