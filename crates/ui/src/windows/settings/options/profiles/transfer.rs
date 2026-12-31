//! Single inspection profile export and previewed import dialogs.
use super::*;
use crate::{controls::labeled_checkbox, services::app_services, store::notices};
use nsh_core::file_dialog::{FileFilter, OpenDialog, SaveDialog};
use open_deveco_core::{DiagnosticSeverity, model::InspectionProfileDocument};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Clone)]
struct Preview {
    document: InspectionProfileDocument,
    source: PathBuf,
    unknown: Vec<String>,
    name: String,
    ignore_unknown: bool,
}

#[derive(Clone)]
enum ImportState {
    Ready(Preview),
    Failed(String),
}

#[derive(Clone, Default)]
struct Transfer {
    generation: u64,
    import: Option<ImportState>,
}

fn state() -> Signal<Transfer> {
    crate::projects::local()
}

fn next_generation(clear_import: bool) -> u64 {
    state().update(|transfer| {
        transfer.generation = transfer.generation.wrapping_add(1);
        if clear_import {
            transfer.import = None;
        }
    });
    state().with_untracked(|transfer| transfer.generation)
}

pub(super) fn reset() {
    state().update(|transfer| {
        transfer.generation = transfer.generation.wrapping_add(1);
        transfer.import = None;
    });
}

fn close() {
    reset();
}

fn current(generation: u64) -> bool {
    store::show_settings_modal()
        && store::settings_page() == SettingsPage::Inspections
        && state().with_untracked(|transfer| transfer.generation == generation)
}

fn fail(generation: u64, error: impl Into<String>) {
    let error = error.into();
    state().update(|transfer| {
        if transfer.generation == generation {
            transfer.import = Some(ImportState::Failed(error));
        }
    });
}

fn set_name(value: &str) {
    state().update(|transfer| {
        if let Some(ImportState::Ready(preview)) = &mut transfer.import {
            preview.name = value.to_owned();
        }
    });
}

fn set_ignore_unknown(value: bool) {
    state().update(|transfer| {
        if let Some(ImportState::Ready(preview)) = &mut transfer.import {
            preview.ignore_unknown = value;
        }
    });
}

fn confirm_import(rules: Rules) {
    let Some(ImportState::Ready(preview)) =
        state().with_untracked(|transfer| transfer.import.clone())
    else {
        return;
    };
    if model::name_issue(&preview.name, false, None).is_some() {
        return;
    }
    let mut overrides = preview.document.overrides();
    if preview.ignore_unknown {
        let known = rules.with_untracked(|draft| {
            draft
                .value
                .iter()
                .map(|rule| rule.code.clone())
                .collect::<BTreeSet<_>>()
        });
        overrides.retain(|code, _| known.contains(code));
    }
    if model::import_profile(
        rules,
        &preview.name,
        overrides,
        preview.document.disable_new_rules,
    ) {
        close();
    }
}

fn export_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let stem = cleaned.trim();
    if stem.is_empty() {
        "profile.json".into()
    } else {
        format!("{stem}.json")
    }
}

pub(super) fn export(rules: Rules) {
    let document = model::export_document(rules);
    let generation = next_generation(false);
    let project = app_services().project;
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let dialog = SaveDialog::new()
                .title(nsh_core::t!("editor_options.export_title"))
                .file_name(export_file_name(&document.name))
                .filter(FileFilter::new("JSON", ["json"]));
            let response = pick_save_path(dialog).await;
            if !current(generation) {
                return;
            }
            match response {
                Ok(Some(path)) => {
                    let target = path.clone();
                    let result =
                        blocking(move || project.write_inspection_profile(&target, &document))
                            .await;
                    if !current(generation) {
                        return;
                    }
                    match result {
                        Ok(Ok(())) => notices::post(
                            notices::Level::Success,
                            nsh_core::t!(
                                "editor_options.profile_exported",
                                path = path.display().to_string()
                            ),
                            None,
                        ),
                        Ok(Err(error)) => notices::post(
                            notices::Level::Error,
                            nsh_core::t!(
                                "editor_options.profile_export_failed",
                                error = error.to_string()
                            ),
                            None,
                        ),
                        Err(error) => notices::post(
                            notices::Level::Error,
                            nsh_core::t!(
                                "editor_options.profile_export_failed",
                                error = error.to_string()
                            ),
                            None,
                        ),
                    }
                }
                Ok(None) => {}
                Err(error) => notices::post(
                    notices::Level::Error,
                    nsh_core::t!(
                        "editor_options.profile_export_failed",
                        error = error.to_string()
                    ),
                    None,
                ),
            }
        })
    });
}

pub(super) fn open_import(rules: Rules) {
    let generation = next_generation(true);
    let project = app_services().project;
    crate::plugins::app_owner().run(|| {
        spawn(async move {
            let picker = OpenDialog::files()
                .title(nsh_core::t!("editor_options.import_title"))
                .filter(FileFilter::new("JSON", ["json"]));
            let response = pick_paths(picker).await;
            if !current(generation) {
                return;
            }
            let path = match response {
                Ok(Some(files)) => files.into_iter().next(),
                Ok(None) => return,
                Err(error) => {
                    fail(generation, error.to_string());
                    return;
                }
            };
            let Some(path) = path else {
                return;
            };
            let source = path.clone();
            let result = blocking(move || project.read_inspection_profile(&source)).await;
            if !current(generation) {
                return;
            }
            match result {
                Ok(Ok(document)) => {
                    let known = rules.with_untracked(|draft| {
                        draft
                            .value
                            .iter()
                            .map(|rule| rule.code.clone())
                            .collect::<BTreeSet<_>>()
                    });
                    let unknown = document
                        .rules
                        .keys()
                        .filter(|code| !known.contains(*code))
                        .cloned()
                        .collect();
                    let name = document.name.clone();
                    state().update(|transfer| {
                        if transfer.generation == generation {
                            transfer.import = Some(ImportState::Ready(Preview {
                                document,
                                source: path,
                                unknown,
                                name,
                                ignore_unknown: true,
                            }));
                        }
                    });
                }
                Ok(Err(error)) => fail(generation, error.to_string()),
                Err(error) => fail(generation, error.to_string()),
            }
        })
    });
}

pub(super) fn dialog(rules: Rules) -> View {
    view().child(tool_window(
        "settings-inspection-profile-import",
        WindowKind::Dialog,
        (560., 700.),
        move || tr_string("editor_options.import_title")(),
        move || state().with(|transfer| transfer.import.is_some()),
        move |visible| {
            if !visible {
                close();
            }
        },
        move || content(rules),
    ))
}

fn content(rules: Rules) -> View {
    crate::modals::dismiss_on_escape(close);
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().background)
        .child(window_title_bar(
            Lucide::Settings,
            tr("editor_options.import_title"),
            None,
        ))
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .p_3()
                .flex_col()
                .gap_2()
                .child(when(
                    move || {
                        state().with(|transfer| {
                            matches!(transfer.import.as_ref(), Some(ImportState::Ready(_)))
                        })
                    },
                    move || ready_body(rules),
                ))
                .child(when(
                    move || {
                        state().with(|transfer| {
                            matches!(transfer.import.as_ref(), Some(ImportState::Failed(_)))
                        })
                    },
                    failed_body,
                )),
        )
}

fn severity_key(severity: DiagnosticSeverity) -> &'static str {
    match severity {
        DiagnosticSeverity::Error => "interaction.error",
        DiagnosticSeverity::Warning => "interaction.warning",
        DiagnosticSeverity::Information => "interaction.info",
        DiagnosticSeverity::Hint => "settings.inspection_hint",
    }
}

fn ready_body(rules: Rules) -> View {
    let Some(preview) = state().with_untracked(|transfer| match &transfer.import {
        Some(ImportState::Ready(preview)) => Some(preview.clone()),
        _ => None,
    }) else {
        return view();
    };
    let source = preview.source.display().to_string();
    let unknown = preview.unknown.clone();
    let summary = nsh_core::t!(
        "editor_options.import_summary",
        count = preview.document.rules.len()
    );
    let disable_new = preview.document.disable_new_rules;
    let invalid = move || {
        state().with(|transfer| match &transfer.import {
            Some(ImportState::Ready(preview)) => {
                model::name_issue(&preview.name, false, None).is_some()
            }
            _ => true,
        })
    };
    let has_issue = move || {
        state().with(|transfer| match &transfer.import {
            Some(ImportState::Ready(preview)) => {
                !preview.name.trim().is_empty()
                    && model::name_issue(&preview.name, false, None).is_some()
            }
            _ => false,
        })
    };
    let issue = move || {
        state().with(|transfer| match &transfer.import {
            Some(ImportState::Ready(preview)) => model::name_issue(&preview.name, false, None)
                .map(|key| tr(key)())
                .unwrap_or_default(),
            _ => SharedString::default(),
        })
    };
    let ignore_unknown = move || {
        state().with(|transfer| match &transfer.import {
            Some(ImportState::Ready(preview)) => preview.ignore_unknown,
            _ => true,
        })
    };
    let field = element_ref();
    let window = nsh_core::element::desktop::current_window();
    let opened = std::cell::Cell::new(false);
    effect(move || {
        if let Some(state) = window.state()
            && state.visible
            && !opened.replace(true)
        {
            if !state.focused {
                window.focus();
            }
            nsh_core::element::after_render(move || field.focus());
        }
    });

    let mut rules_list = view().w_full().flex_col().gap_1();
    if preview.document.rules.is_empty() {
        rules_list = rules_list.child(
            text(tr("editor_options.import_no_rules"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .whitespace_normal(),
        );
    } else {
        for (code, rule) in &preview.document.rules {
            let enabled = if rule.enabled {
                tr("editor_options.import_enabled")()
            } else {
                tr("editor_options.import_disabled")()
            };
            let severity = tr(severity_key(rule.severity))();
            let label = format!("{code} · {enabled} · {severity}");
            rules_list = rules_list.child(
                text(SharedString::from(label))
                    .text_size(px(12.))
                    .text_color(|| theme().foreground)
                    .whitespace_normal(),
            );
        }
    }

    let mut body = view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            text(SharedString::from(nsh_core::t!(
                "editor_options.import_source",
                path = source
            )))
            .w_full()
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground)
            .whitespace_normal(),
        )
        .child(text(tr("editor_options.profile_name")).text_size(px(13.)))
        .child(
            text_field()
                .test_id("inspection.profile.import.name")
                .element_ref(&field)
                .w_full()
                .auto_focus(true)
                .label(tr("editor_options.profile_name"))
                .value(move || {
                    state().with(|transfer| match &transfer.import {
                        Some(ImportState::Ready(preview)) => preview.name.clone(),
                        _ => String::new(),
                    })
                })
                .on_change(|value: &str| set_name(value))
                .on_submit(move |_: &str| confirm_import(rules)),
        )
        .child(when(has_issue, move || {
            text(issue)
                .text_size(px(12.))
                .text_color(|| theme().destructive)
                .whitespace_normal()
        }))
        .child(
            text(SharedString::from(summary))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .whitespace_normal(),
        );
    if disable_new {
        body = body.child(
            text(tr("editor_options.import_disable_new"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground)
                .whitespace_normal(),
        );
    }
    body = body.child(
        text(tr("editor_options.import_rules_title"))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(|| theme().foreground),
    );
    body = body.child(rules_list);
    if !unknown.is_empty() {
        body = body
            .child(
                text(SharedString::from(nsh_core::t!(
                    "editor_options.import_unknown_title",
                    count = unknown.len()
                )))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(crate::theme::warning)
                .whitespace_normal(),
            )
            .child(
                text(tr("editor_options.import_unknown_hint"))
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
                    .whitespace_normal(),
            )
            .child(
                text(SharedString::from(unknown.join(", ")))
                    .w_full()
                    .text_size(px(12.))
                    .text_color(|| theme().muted_foreground)
                    .whitespace_normal(),
            )
            .child(labeled_checkbox(
                move || tr("editor_options.import_skip_unknown")(),
                ignore_unknown,
                set_ignore_unknown,
            ));
    }
    body = body.child(
        view()
            .w_full()
            .flex_row()
            .justify_end()
            .gap_2()
            .flex_shrink_0()
            .child(
                secondary_button(tr("modals.cancel"), close)
                    .test_id("inspection.profile.import.cancel")
                    .min_w(px(72.)),
            )
            .child(
                primary_button(tr("editor_options.import_button"), move || {
                    confirm_import(rules)
                })
                .test_id("inspection.profile.import.confirm")
                .disabled(invalid)
                .min_w(px(72.)),
            ),
    );
    view()
        .w_full()
        .child(scroll().w_full().h(px(500.)).child(body))
}

fn failed_body() -> View {
    let error = state().with(|transfer| match &transfer.import {
        Some(ImportState::Failed(error)) => error.clone(),
        _ => String::new(),
    });
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            text(tr("editor_options.import_failed"))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(SharedString::from(error))
                .test_id("inspection.profile.import.error")
                .text_size(px(12.5))
                .text_color(|| theme().destructive)
                .whitespace_normal(),
        )
        .child(
            view().w_full().flex_row().justify_end().child(
                secondary_button(tr("modals.close"), close)
                    .test_id("inspection.profile.import.close")
                    .min_w(px(72.)),
            ),
        )
}
