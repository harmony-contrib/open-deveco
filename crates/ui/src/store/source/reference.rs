use super::*;
use open_deveco_core::{
    LanguageBuildRequest,
    source::{ApiEntry, DocExport, DocFormat},
};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct NavState {
    pub query: String,
    pub label: Option<String>,
    pub index: usize,
    pub api: Option<u32>,
}

#[derive(Clone)]
pub(crate) enum CompareView {
    Loading {
        api: u32,
        label: String,
    },
    Ready {
        api: u32,
        label: String,
        entry: Option<Box<ApiEntry>>,
    },
    Error {
        api: u32,
        label: String,
        message: String,
    },
}

impl CompareView {
    fn matches(&self, api: u32, label: &str) -> bool {
        match self {
            Self::Loading { api: a, label: l }
            | Self::Ready {
                api: a, label: l, ..
            }
            | Self::Error {
                api: a, label: l, ..
            } => *a == api && l == label,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Reference {
    pub query: String,
    pub items: Arc<Vec<ApiEntry>>,
    pub selection: usize,
    pub back: Vec<NavState>,
    pub forward: Vec<NavState>,
    pub api: Option<u32>,
    pub api_override: Option<u32>,
    pub levels: Vec<(u32, String)>,
    pub compare_api: Option<u32>,
    pub compare: Option<CompareView>,
    pending: Option<NavState>,
    searched: Option<(String, Option<u32>)>,
    pub unavailable: bool,
    pub error: Option<String>,
    pub busy: bool,
}
pub(crate) fn browser() -> Signal<Reference> {
    crate::projects::local::<Reference>()
}
const TAB: RightPanelTab = RightPanelTab::ApiReference;

#[derive(Clone, Copy, Default)]
pub(crate) struct FocusRequest(pub bool);

#[derive(Clone, Copy, Default)]
pub(crate) struct PanelFocused(pub bool);

pub(crate) fn focus_request() -> Signal<FocusRequest> {
    crate::projects::local::<FocusRequest>()
}

pub(crate) fn panel_focused() -> Signal<PanelFocused> {
    crate::projects::local::<PanelFocused>()
}

pub(crate) fn request_focus() {
    focus_request().set(FocusRequest(true));
}

pub(crate) fn clear_focus_request() {
    focus_request().set(FocusRequest(false));
}

pub(crate) fn return_focus_to_editor() {
    crate::projects::after_render(|| {
        crate::plugins::EditorTarget::active().focus_source();
    });
}

pub(crate) fn window_open() -> bool {
    TAB.visible() && dock::Tool::Right(TAB).mode() == dock::Mode::Window
}

pub(crate) fn dismiss_window() {
    if window_open() {
        select_right_stripe_tab(TAB);
        return_focus_to_editor();
    }
}

/// Reveal API Reference in its active dock/window placement without overwriting
/// the existing search query, selection, or navigation history.
pub(crate) fn open_tool_window() {
    dock::ensure_tool(TAB);
    request_focus();
}

pub(crate) fn open() {
    if TAB.visible() {
        dock::ensure_tool(TAB);
        request_focus();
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
    if !TAB.visible() {
        dock::Tool::Right(TAB).set_mode(dock::Mode::Window);
    } else {
        dock::ensure_tool(TAB);
    }
    request_focus();
    browser().update(|s| {
        if s.query != query {
            s.searched = None;
        }
        s.query = query;
        s.back.clear();
        s.forward.clear();
        s.pending = None;
    });
}

/// Requery a mounted browser when a different product or SDK is selected,
/// including after installing declarations into the same SDK location.
pub(crate) fn watch() {
    sdk::load_sdk_config(false);
    let target = computed(|| {
        (
            sdk::reference_sdk(),
            show_settings_modal(),
            browser().with(|s| s.api_override),
        )
    });
    let query = computed(|| browser().with(|s| s.query.clone()));
    effect(move || {
        let levels = untracked(|| app_services().lsp.api_versions());
        if browser().with_untracked(|s| s.levels != levels) {
            browser().update(|s| s.levels = levels);
        }
        let ((root, api), settings, override_api) = target.get();
        let text = query.get();
        if !settings {
            let active_api = override_api.or(api);
            untracked(|| {
                browser().update(|s| {
                    if s.pending.is_none()
                        && !s.items.is_empty()
                        && s.searched.as_ref() == Some(&(text.clone(), active_api))
                    {
                        s.pending = Some(s.snapshot());
                    }
                });
                search(text, root, active_api);
            });
        }
    });
}

fn search(query: String, root: Option<PathBuf>, api: Option<u32>) {
    browser().update(|s| {
        s.busy = true;
        s.error = None;
        s.unavailable = false;
        s.api = api;
        s.searched = Some((query.clone(), api));
    });
    let lsp = app_services().lsp;
    Query::Api.schedule(
        move |_, _| {
            lsp.api_reference_for(&query, root.as_deref(), api)
                .map_err(|e| e.to_string())
        },
        |result| {
            browser().update(|s| {
                let pending = s.pending.take();
                s.busy = false;
                s.items = Arc::default();
                match result {
                    Ok(Some(items)) => s.items = Arc::new(items),
                    Ok(None) => s.unavailable = true,
                    Err(err) => s.error = Some(err),
                }
                if let Some(nav) = pending
                    && nav.query == s.query
                    && nav.api == s.api
                {
                    s.selection = nav
                        .label
                        .as_deref()
                        .and_then(|label| {
                            s.items
                                .iter()
                                .position(|item| item.site.label.eq_ignore_ascii_case(label))
                        })
                        .or_else(|| (nav.index < s.items.len()).then_some(nav.index))
                        .unwrap_or(0);
                } else {
                    s.selection = 0;
                }
            });
            refresh_compare();
        },
    );
}

fn search_current() {
    let (root, api) = sdk::reference_sdk();
    let override_api = browser().with_untracked(|s| s.api_override);
    let query = browser().with_untracked(|s| s.query.clone());
    search(query, root, override_api.or(api));
}

impl Reference {
    fn snapshot(&self) -> NavState {
        NavState {
            query: self.query.clone(),
            label: self
                .items
                .get(self.selection)
                .map(|item| item.site.label.clone()),
            index: self.selection,
            api: self.api,
        }
    }
    pub(crate) fn select(&mut self, i: usize) {
        if i != self.selection && i < self.items.len() {
            let current = self.snapshot();
            self.back.push(current);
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
        let Some(target) = from.pop() else {
            return;
        };
        let current = NavState {
            query: self.query.clone(),
            label: self
                .items
                .get(self.selection)
                .map(|item| item.site.label.clone()),
            index: self.selection,
            api: self.api,
        };
        to.push(current);
        let same_items =
            target.query == self.query && target.api == self.api && !self.items.is_empty();
        if same_items {
            self.selection = target
                .label
                .as_deref()
                .and_then(|label| {
                    self.items
                        .iter()
                        .position(|item| item.site.label.eq_ignore_ascii_case(label))
                })
                .or_else(|| (target.index < self.items.len()).then_some(target.index))
                .unwrap_or(0);
            self.pending = None;
        } else {
            self.query = target.query.clone();
            self.api_override = target.api;
            self.api = target.api;
            self.pending = Some(target);
        }
    }
}

pub(crate) fn select(index: usize) {
    browser().update(|s| s.select(index));
    refresh_compare();
}

pub(crate) fn set_query(query: String) {
    browser().update(|s| {
        if s.query != query {
            s.query = query;
            s.searched = None;
            s.back.clear();
            s.forward.clear();
            s.pending = None;
        }
    });
}

/// Jump to an internal type/symbol, preserving a Back/Forward history entry.
pub(crate) fn jump_to(label: String) {
    let label = label.trim().to_owned();
    if label.is_empty() {
        return;
    }
    let direct = browser().with_untracked(|s| {
        s.items
            .iter()
            .position(|item| item.site.label.eq_ignore_ascii_case(&label))
    });
    if let Some(index) = direct {
        browser().update(|s| s.select(index));
        return;
    }
    let (root, base_api) = sdk::reference_sdk();
    let mut should_search = false;
    browser().update(|s| {
        let current = s.snapshot();
        if s.query != label {
            s.back.push(current);
            s.forward.clear();
            s.query = label.clone();
            s.searched = None;
            should_search = true;
        }
        let api = s.api_override.or(base_api);
        s.pending = Some(NavState {
            query: label.clone(),
            label: Some(label),
            index: 0,
            api,
        });
    });
    if should_search {
        search_current();
    } else {
        refresh_compare();
    }
    let _ = root;
}

pub(crate) fn set_api(api: Option<u32>) {
    let changed = browser().with_untracked(|s| s.api_override != api);
    if !changed {
        return;
    }
    browser().update(|s| {
        s.api_override = api;
        s.searched = None;
        s.back.clear();
        s.forward.clear();
        s.selection = 0;
        s.pending = None;
    });
    search_current();
}

pub(crate) fn set_compare_api(api: Option<u32>) {
    let changed = browser().with_untracked(|s| s.compare_api != api);
    if !changed {
        return;
    }
    browser().update(|s| {
        s.compare_api = api;
        s.compare = None;
    });
    refresh_compare();
}

pub(crate) fn refresh_compare() {
    let target = browser().with_untracked(|s| {
        let api = s.compare_api?;
        let item = s.items.get(s.selection)?;
        Some((api, item.site.label.clone()))
    });
    let Some((api, label)) = target else {
        browser().update(|s| s.compare = None);
        return;
    };
    let needs = browser().with_untracked(|s| {
        !s.compare
            .as_ref()
            .is_some_and(|view| view.matches(api, &label))
    });
    if !needs {
        return;
    }
    let (root, _) = sdk::reference_sdk();
    browser().update(|s| {
        s.compare = Some(CompareView::Loading {
            api,
            label: label.clone(),
        })
    });
    let lsp = app_services().lsp;
    let query = label.clone();
    Query::ApiCompare.schedule(
        move |_, _| {
            lsp.api_reference_for(&query, root.as_deref(), Some(api))
                .map_err(|e| e.to_string())
        },
        move |result| {
            browser().update(|s| {
                if !s.compare_api.is_some_and(|current| current == api) {
                    return;
                }
                let entry = match result {
                    Ok(items) => items.and_then(|items| {
                        items
                            .into_iter()
                            .find(|item| item.site.label.eq_ignore_ascii_case(&label))
                    }),
                    Err(message) => {
                        s.compare = Some(CompareView::Error {
                            api,
                            label: label.clone(),
                            message,
                        });
                        return;
                    }
                };
                s.compare = Some(CompareView::Ready {
                    api,
                    label: label.clone(),
                    entry: entry.map(Box::new),
                });
            });
        },
    );
}

pub(crate) fn navigate(back: bool) {
    browser().update(|s| s.navigate(back));
    let pending = browser().with_untracked(|s| s.pending.is_some());
    if pending {
        search_current();
    } else {
        refresh_compare();
    }
}

pub(crate) fn open_official_docs() {
    let url = browser().with_untracked(|s| {
        s.items
            .get(s.selection)
            .map(|item| item.official_docs_url())
    });
    if let Some(url) = url {
        drop(nsh_core::element::open_url(url));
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
    Query::ApiCompare.cancel();
    Query::Documentation.cancel();
    clear_focus_request();
    panel_focused().set(PanelFocused(false));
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
