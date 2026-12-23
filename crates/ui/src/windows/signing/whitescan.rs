//! WhiteScan trusted-list scan, preview and rule merge inside ObfuscationHelper.
use super::*;
use crate::controls::{
    icon_button, labeled_checkbox, primary_button, secondary_button, spinner_icon, text_field,
};
use crate::services::app_services;
use crate::store::{self, RightPanelTab};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::{
    WhiteScanCategory, WhiteScanDirective, WhiteScanEntry, WhiteScanReport, WhiteScanRequest,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone)]
struct State {
    open: bool,
    busy: bool,
    cancel: Option<Arc<AtomicBool>>,
    report: Option<Arc<WhiteScanReport>>,
    selected: BTreeSet<usize>,
    error: Option<String>,
    message: Option<String>,
    mode: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            busy: false,
            cancel: None,
            report: None,
            selected: BTreeSet::new(),
            error: None,
            message: None,
            mode: "release".into(),
        }
    }
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}

pub(super) fn is_open() -> bool {
    state().with(|s| s.open)
}

fn category_key(category: WhiteScanCategory) -> &'static str {
    match category {
        WhiteScanCategory::StringAccess => "whitescan.category_string_access",
        WhiteScanCategory::JsonModel => "whitescan.category_json_model",
        WhiteScanCategory::Reflection => "whitescan.category_reflection",
        WhiteScanCategory::NapiExport => "whitescan.category_napi_export",
        WhiteScanCategory::NavigationRoute => "whitescan.category_navigation",
        WhiteScanCategory::DynamicImport => "whitescan.category_dynamic_import",
        WhiteScanCategory::Worker => "whitescan.category_worker",
        WhiteScanCategory::HarExport => "whitescan.category_har_export",
        WhiteScanCategory::NamespaceExport => "whitescan.category_namespace",
        WhiteScanCategory::RecordProperty => "whitescan.category_record",
        WhiteScanCategory::CustomDecorator => "whitescan.category_custom_decorator",
        WhiteScanCategory::ValueBucket => "whitescan.category_value_bucket",
        WhiteScanCategory::SoApi => "whitescan.category_so_api",
    }
}

fn directive_key(directive: WhiteScanDirective) -> &'static str {
    match directive {
        WhiteScanDirective::KeepPropertyName => "whitescan.directive_property",
        WhiteScanDirective::KeepFileName => "whitescan.directive_file",
        WhiteScanDirective::KeepGlobalName => "whitescan.directive_global",
        WhiteScanDirective::KeepFile => "whitescan.directive_keep",
    }
}

fn directive_label(directive: WhiteScanDirective) -> SharedString {
    tr(directive_key(directive))()
}

fn row() -> View {
    view().flex_row().items_center().min_w(px(0.)).gap_1()
}

fn stop() {
    if let Some(token) = state().with_untracked(|s| s.cancel.clone()) {
        token.store(true, Ordering::Release);
    }
    state().update(|s| {
        if s.busy {
            s.busy = false;
            s.cancel = None;
            s.error = Some(nsh_core::t!("whitescan.cancelled"));
        }
    });
}

fn close() {
    if let Some(token) = state().with_untracked(|s| s.cancel.clone()) {
        token.store(true, Ordering::Release);
    }
    state().update(|s| {
        s.open = false;
        s.message = None;
        s.busy = false;
        s.cancel = None;
    });
}

pub(super) fn open() {
    if !RightPanelTab::Obfuscation.visible() {
        store::select_right_stripe_tab(RightPanelTab::Obfuscation);
    }
    start();
}

pub(super) fn start() {
    if state().with(|s| s.busy) {
        state().update(|s| {
            s.open = true;
            s.error = Some(nsh_core::t!("whitescan.busy"));
        });
        return;
    }
    let root = store::current_project_root();
    if root.as_os_str().is_empty() {
        state().update(|s| {
            s.open = true;
            s.error = Some(nsh_core::t!("whitescan.unavailable"));
        });
        return;
    }
    if !app_services().lsp.whitescan_available() {
        state().update(|s| {
            s.open = true;
            s.error = Some(nsh_core::t!("whitescan.unavailable"));
        });
        return;
    }
    let mode = super::rules::selected_mode();
    let token = Arc::new(AtomicBool::new(false));
    let task_token = token.clone();
    let request = WhiteScanRequest {
        root,
        modules: Vec::new(),
        mode: mode.clone(),
    };
    state().update(|s| {
        s.open = true;
        s.busy = true;
        s.cancel = Some(token.clone());
        s.error = None;
        s.message = None;
        s.mode = mode;
        s.selected.clear();
    });
    let services = app_services();
    crate::plugins::background_task(
        move |_| {
            services
                .lsp
                .scan_whitescan(&request, &task_token)
                .map_err(|error| error.to_string())
        },
        move |result| {
            state().update(|s| {
                if !s
                    .cancel
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    return;
                }
                s.cancel = None;
                s.busy = false;
                if token.load(Ordering::Acquire) {
                    s.error = Some(nsh_core::t!("whitescan.cancelled"));
                    return;
                }
                match result {
                    Ok(report) => {
                        let selected = (0..report.entries.len()).collect();
                        s.selected = selected;
                        s.report = Some(Arc::new(report));
                        s.error = None;
                    }
                    Err(error) => {
                        s.error = Some(error);
                        s.message = None;
                    }
                }
            });
        },
    );
}

fn toggle_entry(index: usize, on: bool) {
    state().update(|s| {
        if on {
            s.selected.insert(index);
        } else {
            s.selected.remove(&index);
        }
    });
}

fn category_indices(category: WhiteScanCategory) -> Vec<usize> {
    state().with(|s| {
        s.report
            .as_ref()
            .map(|report| {
                report
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| entry.category == category)
                    .map(|(index, _)| index)
                    .collect()
            })
            .unwrap_or_default()
    })
}

fn toggle_category(category: WhiteScanCategory, on: bool) {
    let indices = category_indices(category);
    state().update(|s| {
        for index in indices {
            if on {
                s.selected.insert(index);
            } else {
                s.selected.remove(&index);
            }
        }
    });
}

fn select_all(on: bool) {
    state().update(|s| {
        s.selected.clear();
        if on && let Some(report) = &s.report {
            s.selected.extend(0..report.entries.len());
        }
    });
}

fn selected_entries() -> Vec<WhiteScanEntry> {
    state().with(|s| {
        let Some(report) = &s.report else {
            return Vec::new();
        };
        report
            .entries
            .iter()
            .enumerate()
            .filter(|(index, _)| s.selected.contains(index))
            .map(|(_, entry)| entry.clone())
            .collect()
    })
}

fn apply_selected() {
    if state().with(|s| s.busy) {
        state().update(|s| s.error = Some(nsh_core::t!("whitescan.busy")));
        return;
    }
    if super::rules::dirty() {
        state().update(|s| s.error = Some(nsh_core::t!("whitescan.dirty")));
        return;
    }
    if store::has_dirty_path(|path| {
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("txt"))
    }) {
        state().update(|s| s.error = Some(nsh_core::t!("release.save_first")));
        return;
    }
    let entries = selected_entries();
    if entries.is_empty() {
        state().update(|s| s.error = Some(nsh_core::t!("whitescan.select_entries")));
        return;
    }
    let root = store::current_project_root();
    let mode = state().with_untracked(|s| s.mode.clone());
    let mut grouped = BTreeMap::<String, Vec<WhiteScanEntry>>::new();
    for entry in entries {
        grouped.entry(entry.module.clone()).or_default().push(entry);
    }
    let services = app_services();
    let mut written = Vec::new();
    for (module, entries) in grouped {
        match services
            .build
            .apply_whitescan_rules(&root, &module, &mode, &entries)
        {
            Ok(path) => written.push(path),
            Err(error) => {
                state().update(|s| {
                    s.error = Some(format!("{module}: {error}"));
                    s.message = None;
                });
                return;
            }
        }
    }
    store::files_written(&written);
    super::rules::reload_after_write(&root, &mode);
    state().update(|s| {
        s.error = None;
        s.message = Some(nsh_core::t!("whitescan.merged", files = written.len()));
    });
}

fn go_to(entry: &WhiteScanEntry) {
    let Some(file) = entry.file.clone() else {
        return;
    };
    store::open_diagnostic_location(file, entry.line.max(1) as u32, 1);
    close();
}

fn entry_row(index: usize, entry: WhiteScanEntry) -> View {
    let selected = move || state().with(|s| s.selected.contains(&index));
    let label_entry = entry.clone();
    let label = move || {
        SharedString::from(format!(
            "{} · {} · {}",
            directive_label(label_entry.directive),
            label_entry.value,
            label_entry.module
        ))
    };
    let mut line = row()
        .w_full()
        .px_1()
        .py_0p5()
        .rounded(px(4.))
        .hover(|style| style.bg(|| theme().accent))
        .child(
            view()
                .test_id(&format!("whitescan.entry.{index}"))
                .child(labeled_checkbox(label, selected, move |on| {
                    toggle_entry(index, on)
                })),
        )
        .child(
            text(SharedString::from(entry.reason.clone()))
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        );
    if entry.file.is_some() {
        let target = entry.clone();
        line = line.child(
            icon_button(
                Lucide::ArrowUpRight,
                SharedString::from(format!(
                    "{} · {}",
                    nsh_core::t!("whitescan.source"),
                    target.value
                )),
                || false,
                move || go_to(&target),
            )
            .test_id(&format!("whitescan.source.{index}")),
        );
    }
    line
}

fn preview_text() -> String {
    let entries = selected_entries();
    app_services().lsp.merge_whitescan_rules("", &entries)
}

fn report_view() -> View {
    let Some(report) = state().with(|s| s.report.clone()) else {
        return view().w_full().p_2().child(
            text(tr("whitescan.hint"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    };
    let mut body = view().w_full().flex_col().gap_2();
    body = body.child(
        row()
            .w_full()
            .gap_3()
            .child(
                text(SharedString::from(nsh_core::t!(
                    "whitescan.scanned",
                    files = report.scanned_files,
                    ms = report.duration_ms
                )))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
            )
            .child(
                text(SharedString::from(nsh_core::t!(
                    "whitescan.entries",
                    count = report.entries.len()
                )))
                .flex_1()
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
            )
            .child(secondary_button(tr("whitescan.select_all"), || {
                select_all(true)
            }))
            .child(secondary_button(tr("whitescan.clear"), || {
                select_all(false)
            })),
    );
    for warning in &report.warnings {
        body = body.child(
            text(SharedString::from(warning.clone()))
                .text_size(px(12.))
                .text_color(|| theme().destructive),
        );
    }
    if report.entries.is_empty() {
        body = body.child(
            text(tr("whitescan.no_entries"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    for category in WhiteScanCategory::ALL {
        let indices: Vec<usize> = report
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.category == category)
            .map(|(index, _)| index)
            .collect();
        if indices.is_empty() {
            continue;
        }
        let count = indices.len();
        let indices_for_check = indices.clone();
        let category_label = move || {
            SharedString::from(format!(
                "{} ({})",
                nsh_core::t!(category_key(category)),
                count
            ))
        };
        let checked = move || {
            state().with(|s| {
                indices_for_check
                    .iter()
                    .all(|index| s.selected.contains(index))
            })
        };
        body = body.child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .pt_1()
                .border_t_1()
                .border_color(|| theme().border)
                .child(
                    view()
                        .test_id(&format!("whitescan.category.{}", category_key(category)))
                        .child(labeled_checkbox(category_label, checked, move |on| {
                            toggle_category(category, on)
                        })),
                ),
        );
        for index in indices {
            body = body.child(entry_row(index, report.entries[index].clone()));
        }
    }
    if !report.manual.is_empty() {
        body = body.child(
            view()
                .w_full()
                .flex_col()
                .gap_1()
                .pt_1()
                .border_t_1()
                .border_color(|| theme().border)
                .child(
                    text(tr("whitescan.manual"))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.5))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(tr("whitescan.manual_hint"))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        );
        for item in &report.manual {
            body = body.child(
                text(SharedString::from(format!(
                    "{} · {}:{} · {}",
                    item.expression,
                    item.file
                        .as_ref()
                        .and_then(|path| path.file_name())
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    item.line,
                    item.message
                )))
                .w_full()
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
            );
        }
    }
    body = body.child(
        view()
            .w_full()
            .flex_col()
            .gap_1()
            .pt_1()
            .border_t_1()
            .border_color(|| theme().border)
            .child(
                text(tr("whitescan.preview"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.5))
                    .text_color(|| theme().foreground),
            )
            .child(
                text_field()
                    .multiline(true)
                    .readonly(true)
                    .w_full()
                    .h(px(108.))
                    .value(preview_text)
                    .test_id("whitescan.preview"),
            ),
    );
    body
}

pub(super) fn modal() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    dynamic(modal_content)
}

fn modal_content() -> impl IntoElement {
    let busy = state().with(|s| s.busy);
    let error = state().with(|s| s.error.clone());
    let message = state().with(|s| s.message.clone());
    let body = view()
        .w_full()
        .max_h(px(560.))
        .flex_col()
        .gap_2()
        .child(
            row()
                .w_full()
                .gap_2()
                .child(
                    text(tr("whitescan.title"))
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    icon_button(Lucide::X, tr("modals.cancel"), || false, close)
                        .test_id("whitescan.close"),
                ),
        )
        .child(
            text(tr("whitescan.hint"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    let body = if busy {
        body.child(
            row()
                .w_full()
                .gap_2()
                .child(spinner_icon(14., || color(theme().ring)))
                .child(
                    text(tr("whitescan.running"))
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(secondary_button(tr("whitescan.stop"), stop)),
        )
    } else {
        body
    };
    let body = if let Some(error) = error {
        body.child(
            text(SharedString::from(error))
                .test_id("whitescan.error")
                .text_size(px(12.))
                .text_color(|| theme().destructive),
        )
    } else {
        body
    };
    let body = if let Some(message) = message {
        body.child(
            text(SharedString::from(message))
                .test_id("whitescan.message")
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
    } else {
        body
    };
    let body = body.child(
        scroll()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .child(report_view()),
    );
    let body = body.child(
        row()
            .w_full()
            .justify_end()
            .gap_2()
            .child(secondary_button(tr("whitescan.scan"), start).disabled(busy))
            .child(secondary_button(tr("modals.cancel"), close))
            .child(
                primary_button(tr("whitescan.merge"), apply_selected)
                    .disabled(move || state().with(|s| s.busy || s.selected.is_empty()))
                    .test_id("whitescan.merge"),
            ),
    );
    crate::controls::modal_backdrop(
        tr("whitescan.title"),
        crate::controls::modal_shell(720.)
            .test_id("whitescan.dialog")
            .child(body),
    )
}
