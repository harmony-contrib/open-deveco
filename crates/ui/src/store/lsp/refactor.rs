//! Selection and transaction state for plugin actions. Guests cannot apply
//! returned edits directly or bypass the user-visible preview.
use super::*;
use open_deveco_core::plugin::refactor::{POINT, Provider};

#[derive(Clone)]
struct Choice {
    id: String,
    spec: Provider,
}

#[derive(Clone)]
pub(crate) struct Dialog {
    path: PathBuf,
    source: SharedString,
    generation: u64,
    range: TextRange,
    choices: Vec<Choice>,
    selected: Option<usize>,
    title: String,
    parameter: String,
    preview: Option<PluginPreview>,
    error: Option<SharedString>,
    busy: bool,
}

fn read<T: Default>(f: impl FnOnce(&Dialog) -> T) -> T {
    state().with(|s| s.refactoring.as_ref().map(f).unwrap_or_default())
}
fn update(f: impl FnOnce(&mut Dialog)) {
    state().update(|s| {
        if let Some(dialog) = s.refactoring.as_mut() {
            f(dialog);
        }
    });
}
fn choices(c: &Catalog, path: &Path) -> Vec<Choice> {
    let mut langs = c.providers_for_path(path);
    if LanguageId::from_path(path, c) == LanguageId::Plugin
        && let Some(lang) = c.language_for_path(path)
    {
        langs.push(lang);
    }
    c.contributions(POINT, 1)
        .filter_map(|ext| {
            let spec: Provider = serde_json::from_value(ext.config.clone()).ok()?;
            (ext.executable
                && langs
                    .iter()
                    .any(|l| l.id == spec.language && l.plugin_id == ext.plugin_id))
            .then(|| Choice {
                id: ext.id.clone(),
                spec,
            })
        })
        .collect()
}

pub(crate) fn available() -> bool {
    let c = crate::plugins::catalog();
    c.workspace_active
        && c.contributions(POINT, 1).next().is_some()
        && crate::plugins::source_open()
        && active_file_snapshot().is_some_and(|(path, _)| !choices(&c, &path).is_empty())
}

fn create() -> Option<Dialog> {
    let catalog = app_services().plugins.catalog();
    let (path, source) = active_file_snapshot()?;
    let range = crate::plugins::refactor_range().unwrap_or_else(|| {
        let (line, column) = cursor_position();
        let start = TextPosition { line, column };
        TextRange { start, end: start }
    });
    Some(Dialog {
        choices: choices(&catalog, &path),
        path,
        source,
        range,
        generation: catalog.generation,
        selected: None,
        title: String::new(),
        parameter: String::new(),
        preview: None,
        error: None,
        busy: false,
    })
}

pub(crate) fn open() {
    if let Some(dialog) = create().filter(|d| !d.choices.is_empty()) {
        state().update(|s| s.refactoring = Some(dialog));
    }
}

pub(super) fn preview_code_action(title: String, edit: WorkspaceEdit) {
    let sources = super::preview::sources_for_edit(&edit);
    super::preview::open_refactor_preview_workspace(
        title,
        String::new(),
        String::new(),
        edit,
        sources,
    );
}

pub(crate) fn visible() -> bool {
    state().with(|s| s.refactoring.is_some())
}
pub(crate) fn close() {
    Query::Refactor.cancel();
    state().update(|s| s.refactoring = None);
}
pub(crate) fn title() -> SharedString {
    read(|d| d.title.clone().into())
}
pub(crate) fn parameter() -> String {
    read(|d| d.parameter.clone())
}
pub(crate) fn pending() -> bool {
    read(|d| d.busy)
}
#[allow(dead_code)]
pub(crate) fn details() -> Option<SharedString> {
    read(|d| d.preview.as_ref().map(|p| p.text.clone()))
}
pub(crate) fn error() -> Option<SharedString> {
    read(|d| d.error.clone())
}
pub(crate) fn needs_parameter() -> bool {
    read(|d| d.selected.is_some_and(|i| d.choices[i].spec.parameter))
}
pub(crate) fn options() -> Vec<(usize, String, String, bool)> {
    let locale = ui_language().tag();
    read(|d| {
        d.choices
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    i,
                    c.spec.localized_title(locale).to_owned(),
                    c.spec.kind.clone(),
                    c.spec.selection && d.range.start == d.range.end,
                )
            })
            .collect()
    })
}
pub(crate) fn choose(index: usize) {
    let locale = ui_language().tag();
    Query::Refactor.cancel();
    update(|d| {
        let Some(choice) = d.choices.get(index) else {
            return;
        };
        d.selected = Some(index);
        d.title = choice.spec.localized_title(locale).to_owned();
        d.parameter = choice.spec.default.clone();
        d.preview = None;
        d.error = None;
        d.busy = false;
    });
    if !needs_parameter() {
        submit();
    }
}

pub(crate) fn set_parameter(value: &str) {
    if parameter() != value {
        Query::Refactor.cancel();
        update(|d| {
            d.parameter = value.to_owned();
            d.error = None;
            d.busy = false;
            d.preview = None;
        });
    }
}

fn current() -> bool {
    let generation = app_services().plugins.catalog().generation;
    state().with(|s| {
        s.refactoring
            .as_ref()
            .is_some_and(|d| d.generation == generation && same_revision(s, &d.path, &d.source))
    })
}

fn stale() {
    update(|d| {
        d.busy = false;
        d.preview = None;
        d.error = Some(nsh_core::t!("refactor.stale").into());
    });
}

pub(crate) fn submit() {
    if pending() {
        return;
    }
    if !current() {
        stale();
        return;
    }
    let services = app_services();
    if let Some(preview) = read(|d| d.preview.clone()) {
        match apply_plugin_edit(&services, &preview.edit) {
            Ok(count) => {
                close();
                state().update(|s| {
                    s.status_message = StatusText::Custom(
                        format!("{} · {count}", nsh_core::t!("refactor.applied")).into(),
                    )
                });
            }
            Err(e) => update(|d| {
                d.error = Some(e.into());
                d.preview = None;
            }),
        }
        return;
    }
    let Some((path, text, id, range, param)) = read(|d| {
        Some((
            d.path.clone(),
            d.source.clone(),
            d.choices[d.selected?].id.clone(),
            d.range,
            d.parameter.trim().to_owned(),
        ))
    }) else {
        return;
    };
    if param.is_empty() && needs_parameter() {
        return;
    }
    update(|d| {
        d.busy = true;
        d.error = None;
    });
    Query::Refactor.schedule(
        move |_, _| {
            services
                .lsp
                .refactor(&path, &text, &id, range, &param)
                .map_err(|e| e.to_string())
        },
        move |result| {
            if !current() {
                stale();
                return;
            }
            match result {
                Ok(edit) => {
                    let title = read(|d| d.title.clone());
                    let sources = super::preview::sources_for_edit(&edit);
                    super::preview::open_refactor_preview_workspace(
                        title,
                        String::new(),
                        String::new(),
                        edit,
                        sources,
                    );
                }
                Err(error) => update(|d| {
                    d.busy = false;
                    d.error = Some(error.into());
                }),
            }
        },
    );
}
