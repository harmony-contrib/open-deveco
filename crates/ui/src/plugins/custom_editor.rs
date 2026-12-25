//! A document-bound view owns neither the file nor its undo history. All writes
//! go through the still-mounted primary NSH editor as one atomic edit.
use std::path::PathBuf;

use nsh_base::{editor::EditorCommand, theme};
use nsh_core::prelude::*;
use open_deveco_core::plugin::{Catalog, Extension, Request};
use serde_json::{Value, json};

use super::{
    controller::{background_task, catalog, report_error, workbench},
    editor::{EditorTarget, Target},
    form::Values,
    manager::{self, PanelHost, note},
};
use crate::{
    controls::{scope_chip, secondary_button},
    i18n::tr,
    store,
};

#[derive(Clone, PartialEq)]
pub(super) struct Descriptor {
    id: String,
    provider: String,
    title: String,
    editable: bool,
    default: bool,
    filenames: Vec<String>,
    extensions: Vec<String>,
}

impl Descriptor {
    pub(super) fn parse(entry: &Extension) -> Option<Self> {
        if !entry.executable {
            return None;
        }
        let cfg = &entry.config;
        let patterns = |key: &str| {
            cfg[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let title = cfg["title"].as_str()?.trim();
        if title.is_empty() {
            return None;
        }
        Some(Self {
            id: entry.id.clone(),
            provider: entry.plugin_id.clone(),
            title: title.chars().take(96).collect(),
            default: cfg["default"].as_bool().unwrap_or(false),
            editable: cfg["editable"].as_bool().unwrap_or(false),
            filenames: patterns("filenames"),
            extensions: patterns("extensions"),
        })
    }

    fn access(&self, current: &Catalog) -> Option<bool> {
        let plugin = current
            .plugins
            .iter()
            .find(|p| p.enabled && p.id == self.provider)?;
        let granted = |name: &str| plugin.permissions.iter().any(|p| p == name);
        granted("editor.read-document").then(|| self.editable && granted("editor.edit-document"))
    }

    fn matches(&self, doc: &Document) -> bool {
        self.filenames.iter().any(|f| f == doc.name.as_str())
            || doc
                .path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| self.extensions.iter().any(|s| s.eq_ignore_ascii_case(ext)))
    }
}

#[derive(Clone, PartialEq)]
struct Document {
    index: usize,
    path: PathBuf,
    name: SharedString,
    content: SharedString,
}

fn document() -> Option<Document> {
    let index = EditorTarget::Primary.index()?;
    let entry = store::plugin_file(index)?;
    let content = entry.content?;
    // JSON escaping can multiply the source size by six. Leave room for
    // form values and metadata within the guest's 4 MiB request limit.
    if content.len() > 512 * 1024 {
        return None;
    }
    Some(Document {
        index,
        path: entry.full_path,
        name: entry.display_name,
        content,
    })
}

#[derive(Clone, PartialEq)]
struct Session {
    editor: Descriptor,
    generation: u64,
    document: Document,
    writable: bool,
}

impl Session {
    fn is_current(&self) -> bool {
        super::controller::generation_is_current(self.generation)
            && self.editor.access(&catalog()) == Some(self.writable)
            && document().as_ref() == Some(&self.document)
    }

    fn request(&self, event: &str, action: &str, values: Values) -> Request {
        let mut data = json!({"event":event,"read_only":!self.writable || EditorTarget::Primary.locked(),"locale":store::ui_language().tag()});
        if event == "submit" {
            data["action"] = json!(action);
            data["panel"] = json!({"id":self.editor.id,"values":values});
        }
        Request {
            kind: "editor".into(),
            generation: self.generation,
            command: self.editor.id.clone(),
            language: store::plugin_language_id(&self.document.name),
            target: self.document.name.to_string(),
            text: if event == "close" {
                String::new()
            } else {
                store::format::display(self.document.content.clone()).to_string()
            },
            data,
            ..Default::default()
        }
    }
}

#[derive(Clone, Default)]
struct ViewState {
    active: Option<Session>,
    serial: u64,
    running: bool,
    panel: Option<Value>,
    error: Option<String>,
    undo: Option<SharedString>,
}

fn state() -> Signal<ViewState> {
    crate::projects::local::<ViewState>()
}

pub(super) fn running() -> bool {
    state().with(|s| s.running)
}
pub(super) fn is_open() -> bool {
    state().with(|s| s.active.is_some())
}

pub(super) fn read_only() -> bool {
    state().with(|s| {
        s.active
            .as_ref()
            .is_some_and(|a| !a.writable || EditorTarget::Primary.locked())
    })
}

pub(crate) fn show_source() {
    close();
    EditorTarget::Primary.focus_source();
}

pub(super) fn close() {
    let Some(previous) = state().with_untracked(|s| s.active.clone()) else {
        return;
    };
    state().update(|s| {
        *s = ViewState {
            serial: s.serial + 1,
            ..Default::default()
        }
    });
    if previous.generation == catalog().generation {
        let req = previous.request("close", "", Values::new());
        background_task(
            move |service| service.invoke(req),
            |result| {
                if let Err(error) = result {
                    log::warn!("Plugin editor close: {error}");
                }
            },
        );
    }
}

fn open(editor: &Descriptor) {
    let current = catalog();
    let Some(file) = document() else { return };
    let Some(writable) = editor.access(&current) else {
        return;
    };
    if !editor.matches(&file)
        || state().with_untracked(|s| {
            s.active
                .as_ref()
                .is_some_and(|a| a.editor.id == editor.id && a.document == file)
        })
    {
        return;
    }
    close();
    if let Some((_, api)) = EditorTarget::Primary.api() {
        api.blur();
    }
    state().update(|s| {
        s.active = Some(Session {
            editor: editor.clone(),
            generation: current.generation,
            document: file,
            writable,
        })
    });
    invoke("open", "", Values::new());
}

fn fail(message: String) {
    state().update(|s| {
        s.running = false;
        s.error = Some(message.clone());
    });
    report_error(message);
}

pub(super) fn actions() -> Vec<open_deveco_core::plugin::Action> {
    let mut context = Target::Editor(EditorTarget::Primary).context();
    let Some(id) = state().with(|s| s.active.as_ref().map(|a| a.editor.id.clone())) else {
        return Vec::new();
    };
    context.editor_view = id;
    catalog().actions("commandPalette", &context)
}

pub(super) fn submit(id: &str, values: Values) {
    EditorTarget::Primary.focused();
    if EditorTarget::Primary.locked() {
        return fail(nsh_core::t!("plugins.editor_readonly"));
    }
    let selected = state().with_untracked(|s| {
        let active = s.active.as_ref()?;
        let actions = s.panel.as_ref()?.get("actions")?.as_array()?;
        (!s.running && actions.iter().take(16).any(|a| a.as_str() == Some(id)))
            .then(|| active.editor.provider.clone())
    });
    let allowed = actions();
    if !allowed
        .iter()
        .any(|a| a.enabled && Some(&a.command.plugin_id) == selected.as_ref() && a.command.id == id)
    {
        return fail(nsh_core::t!("plugins.unavailable"));
    }
    invoke("submit", id, values);
}

fn invoke(event: &'static str, action: &str, values: Values) {
    let Some(session) = state().with_untracked(|s| s.active.clone()) else {
        return;
    };
    let revision = EditorTarget::Primary.api().map(|(rev, _)| rev);
    if event == "submit" && revision.is_none() {
        return fail(nsh_core::t!("plugins.stale"));
    }
    if !session.is_current() {
        return close();
    }
    let request = session.request(event, action, values);
    state().update(|s| {
        s.serial += 1;
        s.running = true;
        s.error = None;
    });
    let serial = state().with_untracked(|s| s.serial);
    background_task(
        move |service| service.invoke(request),
        move |result| {
            if state().with_untracked(|s| s.serial != serial) {
                return;
            }
            if !session.is_current() {
                return close();
            }
            let response = match result {
                Ok(value) => value,
                Err(error) => return fail(error),
            };
            if let Some(edit) = response.data.get("editor").and_then(|e| e.get("text")) {
                let Some(text) = edit.as_str().filter(|_| {
                    event == "submit" && session.writable && !EditorTarget::Primary.locked()
                }) else {
                    return fail(nsh_core::t!("plugins.editor_readonly"));
                };
                let Some((now, api)) = EditorTarget::Primary.api() else {
                    return close();
                };
                let source = store::format::display(session.document.content.clone());
                if Some(now) != revision || api.value() != source.as_str() {
                    return fail(nsh_core::t!("plugins.stale"));
                }
                let text = store::format::display(text.to_owned().into());
                if text != source {
                    state().update(|s| s.undo = Some(text.clone()));
                    api.set_value(text.to_string());
                    if api.value() == source.as_str() {
                        state().update(|s| {
                            s.running = false;
                            s.undo = None;
                        });
                    }
                    // on_change refreshes the view from the actual buffer content.
                    return;
                }
            }
            if let Some(message) = response.message {
                store::set_status_custom(message);
            }
            if let Some(panel) = response.data.get("panel").filter(|v| v.is_object()) {
                state().update(|s| {
                    s.panel = Some(panel.clone());
                    s.running = false;
                });
            } else if event == "submit" {
                state().update(|s| s.running = false);
            } else {
                fail(nsh_core::t!("plugins.editor_error"));
            }
        },
    );
}

/// Workspace changes, tab switches, edits in a split, reloads and revocations
/// all invalidate a pending response. A passive refresh cannot modify text.
fn reconcile(current: Option<Document>, generation: u64) {
    let Some(active) = state().with_untracked(|s| s.active.clone()) else {
        return;
    };
    let Some(file) = current else {
        return close();
    };
    if active.generation != generation
        || active.document.index != file.index
        || active.document.path != file.path
    {
        return close();
    }
    if file.content != active.document.content {
        state().update(|s| {
            if s.undo
                .as_ref()
                .is_some_and(|last| last != &store::format::display(file.content.clone()))
            {
                s.undo = None;
            }
            if let Some(active) = s.active.as_mut() {
                active.document = file;
            }
            s.panel = None;
        });
        invoke("refresh", "", Values::new());
    }
}

fn undo() {
    if read_only() {
        return;
    }
    EditorTarget::Primary.focused();
    if let Some((_, api)) = EditorTarget::Primary.api()
        && state().with_untracked(|s| {
            !s.running && s.undo.as_ref().is_some_and(|v| v.as_str() == api.value())
        })
        && api.can_undo()
    {
        state().update(|s| s.undo = None);
        api.run(EditorCommand::Undo);
    }
}

fn editor_body() -> impl IntoElement {
    let panel = computed(|| state().with(|s| s.panel.clone()));
    let host = element_ref();
    host.on_focus_in(|| EditorTarget::Primary.focused());
    view()
        .element_ref(&host)
        .flex_1()
        .w_full()
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .child(
                    secondary_button(tr("plugins.refresh_editor"), || {
                        invoke("refresh", "", Values::new())
                    })
                    .disabled(running),
                )
                .child(when(
                    || is_open() && !read_only(),
                    || {
                        view()
                            .flex_row()
                            .gap_2()
                            .child(
                                secondary_button(tr("plugins.undo_editor"), undo)
                                    .disabled(|| running() || state().with(|s| s.undo.is_none())),
                            )
                            .child(
                                secondary_button(tr("plugins.save_editor"), || {
                                    EditorTarget::Primary.focused();
                                    if !read_only() {
                                        store::save_active_file()
                                    }
                                })
                                .disabled(running),
                            )
                    },
                ))
                .child(when(read_only, || note(tr("plugins.editor_readonly")))),
        )
        .child(when(running, || note(tr("plugins.editor_loading"))))
        .child(dynamic(|| {
            state().with(|s| {
                s.error
                    .iter()
                    .map(|err| {
                        text(SharedString::from(err.clone()))
                            .text_color(|| theme().destructive)
                            .into_element()
                    })
                    .collect::<Vec<_>>()
            })
        }))
        .child(
            scroll()
                .disabled(|| EditorTarget::Primary.locked())
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .child(dynamic(move || {
                    let active = state().with_untracked(|s| s.active.clone());
                    if let (Some(session), Some(body)) = (active, panel.get()) {
                        let form_key = session.document.path.display().to_string();
                        vec![
                            manager::panel(
                                &session.editor.provider,
                                &session.editor.id,
                                &body,
                                PanelHost::Editor,
                                Some(&form_key),
                            )
                            .into_element(),
                        ]
                    } else {
                        Vec::new()
                    }
                })),
        )
}

pub(crate) fn editor_workspace(source: impl IntoElement) -> impl IntoElement {
    let changes = computed(|| {
        let registry = catalog();
        let file = if workbench().editors.is_empty() {
            None
        } else {
            document()
        };
        (file, registry.generation)
    });
    let editors = computed(move || {
        let current = catalog();
        let Some(doc) = changes.get().0 else {
            return Vec::new();
        };
        workbench()
            .editors
            .iter()
            .filter(|e| e.matches(&doc) && e.access(&current).is_some())
            .cloned()
            .collect::<Vec<_>>()
    });
    let previous = stored(None::<(usize, PathBuf)>);
    effect(move || {
        let (file, generation) = changes.get();
        untracked(|| {
            let identity = file.as_ref().map(|f| (f.index, f.path.clone()));
            let switched = previous.replace(identity.clone()) != identity;
            reconcile(file, generation);
            if switched
                && !is_open()
                && let Some(default) = editors.get().iter().find(|e| e.default)
            {
                open(default);
            }
        });
    });
    cleanup(|| untracked(close));
    view()
        .flex_1()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .child(dynamic(move || {
            let available = editors.get();
            if available.is_empty() {
                return Vec::new();
            }
            let mut bar = view()
                .w_full()
                .px_2()
                .py_1()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .bg(|| theme().card)
                .border_b_1()
                .border_color(|| theme().border)
                .child(scope_chip(tr("plugins.source"), || !is_open(), show_source));
            for editor in available {
                let id = editor.id.clone();
                let label = SharedString::from(editor.title.clone());
                bar = bar.child(scope_chip(
                    label,
                    move || state().with(|s| s.active.as_ref().is_some_and(|a| a.editor.id == id)),
                    move || {
                        EditorTarget::Primary.focused();
                        if crate::editor::manifest::apply_if_open() {
                            open(&editor)
                        }
                    },
                ));
            }
            vec![bar.into_element()]
        }))
        // Keep the exact mounted editor alive so plugin edits enter its undo stack.
        .child(
            view()
                .flex_1()
                .w_full()
                .min_h(px(0.0))
                .style_when(is_open, |s| s.hidden())
                .child(source),
        )
        .child(when(is_open, editor_body))
}
