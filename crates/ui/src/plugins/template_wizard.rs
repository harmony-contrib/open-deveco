//! Wizard for declarative `project.template` v2 module scaffolds and their
//! custom fields. Module names and field values are validated before the
//! project service writes any file.
use std::collections::BTreeMap;

use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::plugin::ProjectTemplateV2;

use crate::{
    controls::{primary_button, secondary_button, text_field},
    i18n::tr,
    icons::Lucide,
    modals::dialogs::{dialog_footer, dialog_surface},
    store,
};

use super::{controller::background_task, templates};

#[derive(Clone, Default)]
struct WizardState {
    open: bool,
    template: ProjectTemplateV2,
    values: BTreeMap<String, String>,
    error: String,
    busy: bool,
}

fn state() -> Signal<WizardState> {
    crate::projects::local::<WizardState>()
}

fn open(provider: &str, extension_id: &str) {
    let Some(view) = templates::find_module_template(provider, extension_id) else {
        return;
    };
    let mut values = BTreeMap::new();
    values.insert("module".into(), "feature".into());
    for field in &view.template.fields {
        values.insert(field.key.clone(), field.default.clone());
    }
    state().set(WizardState {
        open: true,
        template: view.template,
        values,
        error: String::new(),
        busy: false,
    });
}

pub(crate) fn open_module(provider: &str, extension_id: &str) {
    open(provider, extension_id);
}

fn close() {
    state().update(|wizard| {
        wizard.open = false;
        wizard.error.clear();
        wizard.busy = false;
    });
}

fn submit() {
    let snapshot = state().with_untracked(|wizard| wizard.clone());
    if snapshot.busy || !snapshot.open {
        return;
    }
    let module = snapshot
        .values
        .get("module")
        .map(String::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    if module.is_empty()
        || module.len() > 64
        || !module
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic())
        || !module
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        state().update(|wizard| wizard.error = nsh_core::t!("plugins.invalid_module_name"));
        return;
    }
    let project = store::project_name().to_string();
    let bundle = store::project_info()
        .bundle_name
        .clone()
        .unwrap_or_default();
    let mut values = snapshot.values.clone();
    values.insert("module".into(), module.clone());
    values.insert("project".into(), project.clone());
    values.insert("projectName".into(), project);
    values.insert("bundle".into(), bundle);
    let rendered = match snapshot.template.render(&values) {
        Ok(rendered) => rendered,
        Err(error) => {
            state().update(|wizard| wizard.error = error);
            return;
        }
    };
    let files: Vec<(String, String)> = rendered.into_iter().collect();
    if snapshot.template.kind == open_deveco_core::plugin::TemplateKind::Project {
        return;
    }
    state().update(|wizard| {
        wizard.busy = true;
        wizard.error.clear();
    });
    let project = crate::services::app_services().project;
    let root = store::current_project_root();
    background_task(
        move |_| {
            project
                .create_scaffold_files(&root, &files)
                .map_err(|error| error.to_string())
        },
        move |result| {
            state().update(|wizard| wizard.busy = false);
            match result {
                Ok(()) => {
                    close();
                    store::refresh_workspace_tree();
                }
                Err(error) => {
                    if let Some(message) = error.strip_prefix("feature not implemented: ") {
                        state().update(|wizard| {
                            wizard.error =
                                format!("{} ({message})", nsh_core::t!("status.not_impl_prefix"))
                        });
                    } else {
                        state().update(|wizard| wizard.error = error);
                    }
                }
            }
        },
    );
}

fn field_row(
    label: SharedString,
    test_id: String,
    value: impl Fn() -> String + 'static,
    change: impl Fn(&str) + 'static,
) -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_3()
        .child(
            text(label)
                .w(px(146.))
                .flex_shrink_0()
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
        .child(
            text_field()
                .key(test_id.clone())
                .test_id(&test_id)
                .flex_1()
                .value(value)
                .on_change(move |next: &str| change(next))
                .on_submit(move |_: &str| submit()),
        )
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let wizard = state();
    let locale = store::ui_language().tag().to_owned();
    let fields = wizard.with_untracked(|current| {
        let mut rows = vec![
            field_row(
                nsh_core::t!("plugins.template_module_name").into(),
                "plugin-template-module".to_owned(),
                move || {
                    wizard.with(|current| current.values.get("module").cloned().unwrap_or_default())
                },
                move |next| {
                    wizard.update(|current| {
                        current.values.insert("module".into(), next.to_owned());
                        current.error.clear();
                    });
                },
            )
            .into_element(),
        ];
        for field in &current.template.fields {
            let key = field.key.clone();
            let set_key = key.clone();
            let label: SharedString = field.localized_title(&locale).to_owned().into();
            let test_id = format!("plugin-template-field-{key}");
            rows.push(
                field_row(
                    label,
                    test_id,
                    move || {
                        wizard.with(|current| current.values.get(&key).cloned().unwrap_or_default())
                    },
                    move |next| {
                        wizard.update(|current| {
                            current.values.insert(set_key.clone(), next.to_owned());
                            current.error.clear();
                        });
                    },
                )
                .into_element(),
            );
        }
        rows
    });
    let busy = move || wizard.with(|w| w.busy);
    let invalid = move || busy() || wizard.with(|w| w.template.files.is_empty());
    dialog_surface(Lucide::Puzzle, "plugins.template_title")
        .child(
            view()
                .w_full()
                .flex_col()
                .gap_3()
                .px(px(24.))
                .py_4()
                .child(
                    text(move || SharedString::from(wizard.with(|w| w.template.title.clone())))
                        .text_size(px(17.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(move || {
                        SharedString::from(wizard.with(|w| w.template.description.clone()))
                    })
                    .text_size(px(12.5))
                    .text_color(|| theme().muted_foreground),
                )
                .children(fields)
                .child(
                    text(move || SharedString::from(wizard.with(|w| w.error.clone())))
                        .test_id("plugin-template-error")
                        .text_size(px(12.5))
                        .text_color(|| theme().destructive),
                ),
        )
        .child(
            dialog_footer()
                .child(view().flex_1())
                .child(secondary_button(tr("modals.cancel"), close).min_w(px(80.)))
                .child(
                    primary_button(tr("plugins.template_create"), submit)
                        .test_id("plugin-template-create")
                        .min_w(px(96.))
                        .disabled(invalid)
                        .style_when(invalid, |s| s.opacity(0.48)),
                ),
        )
}

pub(crate) fn window() -> impl IntoElement {
    let open = computed(move || state().with(|wizard| wizard.open));
    dynamic(move || {
        if !open.get() {
            return None;
        }
        state().with_untracked(|wizard| wizard.open).then(|| {
            crate::windows::tool_window(
                "open-deveco-plugin-template",
                WindowKind::Dialog,
                (560., 440.),
                move || nsh_core::t!("plugins.template_title"),
                move || open.get(),
                |visible| {
                    if !visible {
                        close();
                    }
                },
                content,
            )
        })
    })
}
