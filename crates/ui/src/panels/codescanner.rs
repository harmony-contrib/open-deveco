//! Docked CodeScanner tool window: configuration, scan execution and results.
use crate::{
    controls::{
        button, icon_button, icon_menu, labeled_checkbox, lucide_icon, menu_action, modal_shell,
        primary_button, scope_chip, secondary_button, spinner_icon, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store::{self, BottomTab},
};
use nsh_base::{ButtonElement, theme};
use nsh_core::{file_dialog::SaveDialog, prelude::*};
use open_deveco_core::{
    CodeScanRequest, CodeScanRisk, CodeScannerAvailability, CodeScannerCategory, CodeScannerConfig,
    CodeScannerFinding, CodeScannerFormat, CodeScannerReport, CodeScannerSeverity, FileEdit,
    TextEdit, TextPosition, TextRange, WorkspaceEdit,
};
use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone)]
struct State {
    config: CodeScannerConfig,
    draft: CodeScannerConfig,
    exclude_text: String,
    config_open: bool,
    busy: bool,
    cancel: Option<Arc<AtomicBool>>,
    report: Option<Arc<CodeScannerReport>>,
    error: Option<String>,
    status: Option<String>,
    availability: Option<CodeScannerAvailability>,
    selected: Option<usize>,
    filter: Option<CodeScannerCategory>,
    severity: Option<CodeScannerSeverity>,
    collapsed: BTreeSet<CodeScanRisk>,
}

impl Default for State {
    fn default() -> Self {
        let config = CodeScannerConfig::default();
        Self {
            draft: config.clone(),
            exclude_text: config.exclude.join("\n"),
            config,
            config_open: false,
            busy: false,
            cancel: None,
            report: None,
            error: None,
            status: None,
            availability: None,
            selected: None,
            filter: None,
            severity: None,
            collapsed: BTreeSet::new(),
        }
    }
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}

fn row() -> View {
    view().flex_row().items_center().min_w(px(0.)).gap_1()
}

pub(crate) fn config_open() -> bool {
    state().with(|s| s.config_open)
}

fn category_key(category: CodeScannerCategory) -> &'static str {
    match category {
        CodeScannerCategory::PrivacyCompliance => "codescanner.category_privacy",
        CodeScannerCategory::Security => "codescanner.category_security",
        CodeScannerCategory::ApiCompliance => "codescanner.category_api",
    }
}

fn risk_key(risk: CodeScanRisk) -> &'static str {
    match risk {
        CodeScanRisk::Critical => "codescanner.group_critical",
        CodeScanRisk::High => "codescanner.group_high",
        CodeScanRisk::Medium => "codescanner.group_medium",
        CodeScanRisk::Low => "codescanner.group_low",
    }
}

fn category_label(category: CodeScannerCategory) -> SharedString {
    tr(category_key(category))()
}

fn risk_label(risk: CodeScanRisk) -> SharedString {
    tr(risk_key(risk))()
}

fn severity_key(severity: CodeScannerSeverity) -> &'static str {
    match severity {
        CodeScannerSeverity::Fatal => "codescanner.severity_fatal",
        CodeScannerSeverity::Error => "codescanner.severity_error",
        CodeScannerSeverity::Warn => "codescanner.severity_warn",
    }
}

fn matches_filters(
    finding: &CodeScannerFinding,
    category: Option<CodeScannerCategory>,
    severity: Option<CodeScannerSeverity>,
) -> bool {
    category.is_none_or(|category| finding.category == category)
        && severity.is_none_or(|severity| finding.risk.severity() == severity)
}

/// Filtering must not leave the detail pane pointing at a hidden finding.
fn clear_hidden_selection(state: &mut State) {
    let Some(index) = state.selected else {
        return;
    };
    let visible = state
        .report
        .as_ref()
        .and_then(|report| report.findings.get(index))
        .is_some_and(|finding| matches_filters(finding, state.filter, state.severity));
    if !visible {
        state.selected = None;
    }
}

fn set_category(category: Option<CodeScannerCategory>) {
    state().update(|s| {
        s.filter = category;
        clear_hidden_selection(s);
    });
}

fn toggle_category(category: CodeScannerCategory) {
    state().update(|s| {
        s.filter = if s.filter == Some(category) {
            None
        } else {
            Some(category)
        };
        clear_hidden_selection(s);
    });
}

fn set_severity(severity: Option<CodeScannerSeverity>) {
    state().update(|s| {
        s.severity = severity;
        clear_hidden_selection(s);
    });
}

fn reset_severity() -> bool {
    if state().with_untracked(|s| s.severity.is_none()) {
        return false;
    }
    set_severity(None);
    true
}

fn parse_exclude(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let value = line.trim();
        if !value.is_empty() && !out.iter().any(|item| item == value) {
            out.push(value.to_owned());
        }
    }
    out
}

fn modules() -> Vec<String> {
    store::release_modules()
        .into_iter()
        .map(|module| module.name)
        .collect()
}

fn refresh_availability() -> CodeScannerAvailability {
    let availability = app_services().lsp.code_scanner_status();
    state().update(|s| s.availability = Some(availability.clone()));
    availability
}

pub(crate) fn open_config() {
    if !BottomTab::CodeScanner.visible() {
        store::select_bottom_stripe_tab(BottomTab::CodeScanner);
    }
    refresh_availability();
    state().update(|s| {
        s.draft = s.config.clone();
        s.exclude_text = s.draft.exclude.join("\n");
        s.config_open = true;
        s.error = None;
    });
}

fn close_config() {
    state().update(|s| s.config_open = false);
}

fn save_config() {
    let draft = state().with_untracked(|s| {
        let mut draft = s.draft.clone();
        draft.exclude = parse_exclude(&s.exclude_text);
        draft
    });
    if draft.categories.is_empty() {
        state().update(|s| {
            s.error = Some(nsh_core::t!("codescanner.choose_category"));
            s.draft = draft;
        });
        return;
    }
    state().update(|s| {
        s.config = draft;
        s.config_open = false;
        s.error = None;
    });
}

fn toggle_module(name: String, on: bool) {
    let all = modules();
    state().update(|s| {
        let mut selected = if s.draft.modules.is_empty() {
            all.clone()
        } else {
            s.draft.modules.clone()
        };
        if on {
            if !selected.contains(&name) {
                selected.push(name.clone());
            }
        } else {
            selected.retain(|module| module != &name);
        }
        if selected.is_empty() {
            // An empty module list means the entire project. Block removing
            // the last selected module instead of silently widening scope.
            selected.push(name);
        }
        if !all.is_empty() && selected.len() == all.len() {
            s.draft.modules.clear();
        } else {
            s.draft.modules = selected;
        }
    });
}

pub(crate) fn scan() {
    if state().with(|s| s.busy) {
        return;
    }
    if !BottomTab::CodeScanner.visible() {
        store::select_bottom_stripe_tab(BottomTab::CodeScanner);
    }
    let root = store::current_project_root();
    if root.as_os_str().is_empty() {
        state().update(|s| s.error = Some(nsh_core::t!("codescanner.no_project")));
        return;
    }
    let config = state().with(|s| s.config.clone());
    if config.categories.is_empty() {
        state().update(|s| s.error = Some(nsh_core::t!("codescanner.choose_category")));
        return;
    }
    let availability = refresh_availability();
    if !availability.builtin_available {
        state().update(|s| s.error = Some(nsh_core::t!("codescanner.unavailable")));
        return;
    }
    let token = Arc::new(AtomicBool::new(false));
    let task_token = token.clone();
    let request = CodeScanRequest { root, config };
    state().update(|s| {
        s.busy = true;
        s.error = None;
        s.status = None;
        s.selected = None;
        s.cancel = Some(token.clone());
    });
    let services = app_services();
    crate::plugins::background_task(
        move |_| {
            services
                .lsp
                .scan_code(&request, &task_token)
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
                    s.error = Some(nsh_core::t!("codescanner.cancelled"));
                    return;
                }
                match result {
                    Ok(report) => {
                        s.error = None;
                        s.selected = None;
                        s.report = Some(Arc::new(report));
                    }
                    Err(error) => s.error = Some(error),
                }
            });
        },
    );
}

fn stop() {
    if let Some(token) = state().with_untracked(|s| s.cancel.clone()) {
        token.store(true, Ordering::Release);
    }
    state().update(|s| {
        if !s.busy {
            return;
        }
        s.busy = false;
        s.cancel = None;
        s.error = Some(nsh_core::t!("codescanner.cancelled"));
    });
}

fn go_to(finding: &CodeScannerFinding) {
    store::open_diagnostic_location(
        finding.file.clone(),
        finding.line as u32,
        finding.column as u32,
    );
}

fn fix_edit(finding: &CodeScannerFinding) -> Option<WorkspaceEdit> {
    let fix = finding.fix.as_ref()?;
    Some(WorkspaceEdit {
        file_edits: vec![FileEdit {
            file: finding.file.clone(),
            edits: vec![TextEdit {
                range: TextRange {
                    start: TextPosition {
                        line: fix.start_line.saturating_sub(1) as u32,
                        column: fix.start_column.saturating_sub(1) as u32,
                    },
                    end: TextPosition {
                        line: fix.end_line.saturating_sub(1) as u32,
                        column: fix.end_column.saturating_sub(1) as u32,
                    },
                },
                new_text: fix.replacement.clone(),
            }],
        }],
        snapshot: None,
    })
}

fn apply_fix(index: usize) {
    let Some(finding) = state().with_untracked(|s| {
        s.report
            .as_ref()
            .and_then(|report| report.findings.get(index).cloned())
    }) else {
        return;
    };
    let Some(edit) = fix_edit(&finding) else {
        return;
    };
    match store::apply_workspace_edit(&app_services(), edit, "CodeScanner") {
        Ok(_) => state().update(|s| {
            s.error = None;
            s.status = Some(nsh_core::t!("codescanner.fixed"));
        }),
        Err(error) => state().update(|s| {
            s.error = Some(nsh_core::t!("codescanner.fix_failed"));
            s.status = Some(error);
        }),
    }
}

fn export(format: CodeScannerFormat) {
    let Some(report) = state().with_untracked(|s| s.report.clone()) else {
        return;
    };
    let services = app_services();
    let root = store::current_project_root();
    let file_name = format!("code-scanner.{}", format.extension());
    spawn(async move {
        let dialog = SaveDialog::new()
            .directory(root.clone())
            .file_name(file_name)
            .title(nsh_core::t!("codescanner.export"));
        match pick_save_path(dialog).await {
            Ok(Some(path)) => crate::plugins::background_task(
                move |_| {
                    let text = services
                        .lsp
                        .export_code_scan(&root, &report, format)
                        .map_err(|error| error.to_string())?;
                    services
                        .project
                        .write_project_file(&path, &text)
                        .map_err(|error| error.to_string())?;
                    Ok(path)
                },
                move |result| match result {
                    Ok(path) => {
                        state().update(|s| s.error = None);
                        store::set_status_custom(format!(
                            "{} · {}",
                            nsh_core::t!("codescanner.exported"),
                            path.display()
                        ));
                    }
                    Err(error) => state().update(|s| s.error = Some(error)),
                },
            ),
            Ok(None) => {}
            Err(error) => state().update(|s| s.error = Some(error.to_string())),
        }
    });
}

fn hint(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .w_full()
        .text_size(px(12.))
        .text_color(|| theme().muted_foreground)
}

fn availability_view(availability: Option<&CodeScannerAvailability>) -> View {
    let mut view = view().w_full().flex_col().gap_1();
    let Some(availability) = availability else {
        return view;
    };
    if !availability.builtin_available {
        view = view.child(hint("codescanner.unavailable"));
    } else {
        view = view.child(
            text(tr("codescanner.builtin_ready"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    if !availability.sdk_available {
        view = view.child(hint("codescanner.sdk_missing"));
    }
    if availability.external_available {
        view = view.child(
            text(SharedString::from(nsh_core::t!(
                "codescanner.external_ready",
                path = availability
                    .external_tool
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default()
            )))
            .text_size(px(12.))
            .text_color(|| theme().muted_foreground),
        );
    } else {
        view = view.child(hint("codescanner.external_missing"));
    }
    view
}

fn config_modal() -> View {
    crate::modals::dismiss_on_escape(close_config);
    let all_modules = modules();
    let mut modules_box = view().w_full().flex_col().gap_1();
    if all_modules.is_empty() {
        modules_box = modules_box.child(
            text(tr("codescanner.all_modules"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    } else {
        for name in all_modules {
            let label = name.clone();
            let value = name.clone();
            let checked = move || {
                state().with(|s| s.draft.modules.is_empty() || s.draft.modules.contains(&value))
            };
            let toggle_name = name;
            modules_box = modules_box.child(labeled_checkbox(
                move || SharedString::from(label.clone()),
                checked,
                move |on| toggle_module(toggle_name.clone(), on),
            ));
        }
    }
    let mut categories_box = view().w_full().flex_col().gap_1();
    for category in CodeScannerCategory::ALL {
        let checked = move || state().with(|s| s.draft.categories.contains(&category));
        categories_box = categories_box.child(labeled_checkbox(
            tr(category_key(category)),
            checked,
            move |on| {
                state().update(|s| {
                    if on {
                        if !s.draft.categories.contains(&category) {
                            s.draft.categories.push(category);
                        }
                    } else {
                        s.draft.categories.retain(|item| *item != category);
                    }
                });
            },
        ));
    }
    let availability = state().with(|s| s.availability.clone());
    modal_shell(560.)
        .test_id("codescanner.dialog")
        .child(
            row()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    text(tr("codescanner.config_title"))
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.))
                        .text_color(|| theme().foreground),
                )
                .child(icon_button(
                    Lucide::X,
                    tr("modals.cancel"),
                    || false,
                    close_config,
                )),
        )
        .child(
            text(tr("codescanner.targets"))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
        .child(modules_box)
        .child(
            text(tr("codescanner.categories"))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
        .child(categories_box)
        .child(
            text(tr("codescanner.exclude"))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
        .child(
            text_field()
                .multiline(true)
                .w_full()
                .h(px(74.))
                .placeholder(tr_string("codescanner.exclude_hint"))
                .value(|| state().with(|s| s.exclude_text.clone()))
                .on_change(|value: &str| {
                    state().update(|s| {
                        s.exclude_text = value.to_owned();
                        s.draft.exclude = parse_exclude(value);
                    });
                })
                .test_id("codescanner.exclude"),
        )
        .child(labeled_checkbox(
            tr("codescanner.include_native"),
            || state().with(|s| s.draft.include_native),
            move |on| state().update(|s| s.draft.include_native = on),
        ))
        .child(availability_view(availability.as_ref()))
        .child(
            row()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    secondary_button(tr("modals.cancel"), close_config)
                        .test_id("codescanner.config.cancel"),
                )
                .child(
                    primary_button(tr("codescanner.save"), save_config)
                        .test_id("codescanner.config.save"),
                ),
        )
}

fn export_menu() -> impl IntoElement {
    dynamic(move || {
        if state().with(|s| s.busy || s.report.is_none()) {
            return icon_button(Lucide::Download, tr("codescanner.export"), || false, || {})
                .disabled(true)
                .test_id("codescanner.export")
                .into_element();
        }
        icon_menu(Lucide::Download, "codescanner.export", 26.)
            .children(
                [
                    ("codescanner.format_json", CodeScannerFormat::Json),
                    ("codescanner.format_sarif", CodeScannerFormat::Sarif),
                    ("codescanner.format_html", CodeScannerFormat::Html),
                    ("codescanner.format_markdown", CodeScannerFormat::Markdown),
                ]
                .into_iter()
                .map(|(key, format)| menu_action(tr(key), move || export(format)).into_element()),
            )
            .into_element()
    })
}

fn toolbar() -> View {
    super::panel_toolbar()
        .child(super::panel_title(BottomTab::CodeScanner))
        .child(view().flex_1())
        .child(
            icon_button(
                Lucide::Settings,
                tr("codescanner.config"),
                || false,
                open_config,
            )
            .test_id("codescanner.config"),
        )
        .child(
            icon_button(Lucide::Play, tr("codescanner.scan"), || false, scan)
                .disabled(|| state().with(|s| s.busy))
                .test_id("codescanner.scan"),
        )
        .child(
            icon_button(Lucide::Square, tr("codescanner.stop"), || false, stop)
                .disabled(|| !state().with(|s| s.busy))
                .test_id("codescanner.stop"),
        )
        .child(
            view()
                .test_id("codescanner.export-menu")
                .child(export_menu()),
        )
        .child(super::hide_tool())
}

fn banners() -> View {
    let mut view = view().w_full().flex_col().gap_1().px_2().py_1();
    if state().with(|s| s.error.is_some()) {
        view = view.child(super::error_banner(|| {
            SharedString::from(state().with(|s| s.error.clone().unwrap_or_default()))
        }));
    }
    if state().with(|s| s.busy) {
        view = view.child(
            row()
                .w_full()
                .gap_2()
                .items_center()
                .child(spinner_icon(14., || color(theme().ring)))
                .child(
                    text(tr("codescanner.running"))
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                ),
        );
    }
    if state().with(|s| {
        s.availability
            .as_ref()
            .is_some_and(|availability| !availability.builtin_available)
    }) {
        view = view.child(hint("codescanner.unavailable"));
    }
    if state().with(|s| {
        s.availability.as_ref().is_some_and(|availability| {
            availability.builtin_available && !availability.sdk_available
        })
    }) {
        view = view.child(hint("codescanner.sdk_missing"));
    }
    if state().with(|s| {
        s.availability.as_ref().is_some_and(|availability| {
            availability.builtin_available && !availability.external_available
        })
    }) {
        view = view.child(hint("codescanner.external_missing"));
    }
    if let Some(status) = state().with(|s| s.status.clone()) {
        view = view.child(
            text(SharedString::from(status))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    view
}

fn filter_label(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .mr_1()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(|| theme().muted_foreground)
}

fn severity_chip(
    severity: Option<CodeScannerSeverity>,
    anchor: ElementRef,
    test_id: &str,
    label: impl IntoReactive<SharedString>,
) -> ButtonElement {
    scope_chip(
        label,
        move || state().with(|s| s.severity == severity),
        move || set_severity(severity),
    )
    .test_id(test_id)
    .element_ref(&anchor)
    .focusable(true)
    .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
}

fn filters() -> View {
    let filters_ref = element_ref();
    let all_severity = element_ref();
    let focused = signal(false);
    filters_ref.on_focus_in(move || focused.set(true));
    filters_ref.on_focus_out(move || focused.set(false));
    effect(move || {
        if focused.get() {
            nsh_core::element::on_key_with(
                "escape",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| {
                    if crate::modals::is_open() {
                        return;
                    }
                    if reset_severity() {
                        nsh_core::element::after_render(move || all_severity.focus());
                    }
                },
            );
        }
    });

    let mut severity_bar = row().w_full().flex_wrap().items_center().gap_1();
    severity_bar = severity_bar.child(filter_label("codescanner.severity"));
    severity_bar = severity_bar.child(severity_chip(
        None,
        all_severity,
        "codescanner.severity.all",
        tr("codescanner.filter_all"),
    ));
    for severity in CodeScannerSeverity::ALL {
        severity_bar = severity_bar.child(severity_chip(
            Some(severity),
            element_ref(),
            &format!("codescanner.severity.{}", severity.id()),
            tr(severity_key(severity)),
        ));
    }

    let mut category_bar = row().w_full().flex_wrap().items_center().gap_1();
    category_bar = category_bar.child(filter_label("codescanner.category"));
    category_bar = category_bar.child(
        scope_chip(
            tr("codescanner.filter_all"),
            || state().with(|s| s.filter.is_none()),
            || set_category(None),
        )
        .test_id("codescanner.filter.all"),
    );
    for category in CodeScannerCategory::ALL {
        category_bar = category_bar.child(
            scope_chip(
                category_label(category),
                move || state().with(|s| s.filter == Some(category)),
                move || toggle_category(category),
            )
            .test_id(&format!("codescanner.filter.{}", category.id())),
        );
    }

    view()
        .element_ref(&filters_ref)
        .w_full()
        .flex_col()
        .gap_1()
        .px_2()
        .py_1()
        .child(severity_bar)
        .child(category_bar)
}

fn risk_header(risk: CodeScanRisk, count: usize, collapsed: bool) -> impl IntoElement {
    button()
        .w_full()
        .h(px(26.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || {
            state().update(|s| {
                if !s.collapsed.remove(&risk) {
                    s.collapsed.insert(risk);
                }
            });
        })
        .test_id(&format!("codescanner.risk.{}", risk.id()))
        .accessibility_label(SharedString::from(format!(
            "{} ({count})",
            risk_label(risk)
        )))
        .child(lucide_icon(
            if collapsed {
                Lucide::ChevronRight
            } else {
                Lucide::ChevronDown
            },
            13.,
            || color(theme().muted_foreground),
        ))
        .child(
            text(SharedString::from(format!(
                "{} ({count})",
                risk_label(risk)
            )))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(|| theme().foreground),
        )
}

fn finding_row(report: &CodeScannerReport, index: usize) -> impl IntoElement {
    let finding = report.findings[index].clone();
    let risk = finding.risk;
    let selected = move || state().with(|s| s.selected == Some(index));
    let file = finding
        .file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| finding.file.display().to_string());
    let location = format!("{file}:{}:{}", finding.line, finding.column);
    button()
        .w_full()
        .min_w(px(0.))
        .h(px(26.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(px(4.))
        .selected(selected)
        .style_when(selected, |style| style.bg(|| theme().sidebar_accent))
        .hover(|style| style.bg(|| theme().accent))
        .on_press(move || state().update(|s| s.selected = Some(index)))
        .test_id(&format!("codescanner.finding.{index}"))
        .accessibility_label(SharedString::from(format!(
            "{} · {location}",
            finding.title
        )))
        .child(lucide_icon(
            match risk {
                CodeScanRisk::Critical => Lucide::Shield,
                _ => Lucide::ShieldCheck,
            },
            13.,
            move || {
                color(match risk {
                    CodeScanRisk::Critical | CodeScanRisk::High => theme().destructive,
                    CodeScanRisk::Medium => theme().ring,
                    CodeScanRisk::Low => theme().muted_foreground,
                })
            },
        ))
        .child(
            text(SharedString::from(finding.title.clone()))
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
        .child(
            text(SharedString::from(location))
                .truncate()
                .max_w(px(180.))
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
}

fn results_list() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(filters())
        .child(dynamic(|| {
            let Some(report) = state().with(|s| s.report.clone()) else {
                return view().p_3().child(hint("codescanner.idle")).into_element();
            };
            let (filter, severity) = state().with(|s| (s.filter, s.severity));
            let mut body = view().w_full().flex_col().gap_1();
            let mut any = false;
            for risk in CodeScanRisk::ALL {
                let indices: Vec<usize> = report
                    .findings
                    .iter()
                    .enumerate()
                    .filter(|(_, finding)| {
                        finding.risk == risk && matches_filters(finding, filter, severity)
                    })
                    .map(|(index, _)| index)
                    .collect();
                if indices.is_empty() {
                    continue;
                }
                any = true;
                let collapsed = state().with(|s| s.collapsed.contains(&risk));
                body = body.child(risk_header(risk, indices.len(), collapsed));
                if !collapsed {
                    for index in indices {
                        body = body.child(finding_row(&report, index));
                    }
                }
            }
            if !any {
                body = body.child(view().p_3().child(hint("codescanner.empty")));
            }
            body.into_element()
        }))
}

fn detail_pane() -> impl IntoElement {
    dynamic(|| {
        let selected = state().with(|s| {
            let index = s.selected?;
            let finding = s.report.as_ref()?.findings.get(index)?.clone();
            matches_filters(&finding, s.filter, s.severity).then_some((index, finding))
        });
        let Some((index, finding)) = selected else {
            return view()
                .p_3()
                .w_full()
                .child(hint("codescanner.select_finding"))
                .into_element();
        };
        let root = store::current_project_root();
        let relative = finding
            .file
            .strip_prefix(&root)
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| finding.file.display().to_string());
        let location = format!("{relative}:{}:{}", finding.line, finding.column);
        let finding_for_source = finding.clone();
        let mut body = view()
            .w_full()
            .p_3()
            .flex_col()
            .gap_2()
            .child(
                text(SharedString::from(finding.title.clone()))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.))
                    .text_color(|| theme().foreground),
            )
            .child(
                text(SharedString::from(format!(
                    "{} · {} · {}",
                    category_label(finding.category),
                    risk_label(finding.risk),
                    finding.rule
                )))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
            )
            .child(
                text(SharedString::from(finding.message.clone()))
                    .test_id("codescanner.details")
                    .text_size(px(12.))
                    .text_color(|| theme().foreground),
            )
            .child(
                text(SharedString::from(location))
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
            );
        if let Some(module) = &finding.module {
            body = body.child(
                text(SharedString::from(nsh_core::t!(
                    "codescanner.module",
                    name = module
                )))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
            );
        }
        if !finding.snippet.is_empty() {
            body = body.child(
                text(SharedString::from(finding.snippet.clone()))
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
            );
        }
        if let Some(reference) = &finding.reference {
            body = body.child(
                text(SharedString::from(format!(
                    "{}: {reference}",
                    nsh_core::t!("codescanner.reference")
                )))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
            );
        }
        let mut actions = row().w_full().gap_2().child(
            secondary_button(tr("codescanner.go_to_source"), move || {
                go_to(&finding_for_source)
            })
            .test_id("codescanner.source"),
        );
        if let Some(fix) = &finding.fix {
            let fix_title = fix.title.clone();
            actions = actions.child(
                primary_button(tr("codescanner.apply_fix"), move || apply_fix(index))
                    .test_id("codescanner.fix"),
            );
            body = body.child(
                text(SharedString::from(format!(
                    "{}: {fix_title}",
                    nsh_core::t!("codescanner.fix")
                )))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
            );
        }
        body.child(actions).into_element()
    })
}

pub(crate) fn panel() -> View {
    effect(move || {
        if state().with_untracked(|s| s.availability.is_none()) {
            refresh_availability();
        }
    });
    view()
        .test_id("codescanner.panel")
        .size_full()
        .min_h(px(0.))
        .flex_col()
        .child(toolbar())
        .child(dynamic(banners))
        .child(when(config_open, || {
            modal_backdrop(tr("codescanner.config_title"), config_modal())
        }))
        .child(
            row()
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .child(
                    scroll()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .min_h(px(0.))
                        .child(results_list()),
                )
                .child(
                    view()
                        .w(px(280.))
                        .flex_shrink_0()
                        .h_full()
                        .border_l_1()
                        .border_color(|| theme().border)
                        .child(scroll().size_full().child(detail_pane())),
                ),
        )
}

fn modal_backdrop(title: impl IntoReactive<SharedString>, content: impl IntoElement) -> View {
    crate::controls::modal_backdrop(title, content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::LanguageOption;
    use crate::services::set_app_services;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use open_deveco_core::{
        CodeScannerFinding, CodeScannerFix, CoreError, CoreResult, Diagnostic, LanguageId,
        LspService,
    };
    use std::path::PathBuf;

    fn mock_report() -> CodeScannerReport {
        CodeScannerReport {
            root: PathBuf::new(),
            engine: "mock".into(),
            scanned_files: 2,
            duration_ms: 12,
            config: CodeScannerConfig::default(),
            findings: vec![
                CodeScannerFinding {
                    rule: "security/plaintext-http".into(),
                    category: CodeScannerCategory::Security,
                    risk: CodeScanRisk::High,
                    title: "Plaintext HTTP endpoint".into(),
                    message: "Use HTTPS".into(),
                    file: PathBuf::from("/tmp/Index.ets"),
                    line: 1,
                    column: 1,
                    end_line: 1,
                    end_column: 8,
                    module: Some("entry".into()),
                    snippet: "const url = 'http://example.com'".into(),
                    fix: Some(CodeScannerFix {
                        title: "Use HTTPS".into(),
                        start_line: 1,
                        start_column: 14,
                        end_line: 1,
                        end_column: 21,
                        replacement: "https://".into(),
                        automatic: true,
                    }),
                    reference: Some("CWE-319".into()),
                },
                CodeScannerFinding {
                    rule: "privacy/clipboard-access".into(),
                    category: CodeScannerCategory::PrivacyCompliance,
                    risk: CodeScanRisk::Medium,
                    title: "Clipboard access".into(),
                    message: "Reads clipboard".into(),
                    file: PathBuf::from("/tmp/Index.ets"),
                    line: 2,
                    column: 1,
                    end_line: 2,
                    end_column: 4,
                    module: Some("entry".into()),
                    snippet: "pb.getData()".into(),
                    fix: None,
                    reference: Some("CWE-200".into()),
                },
            ],
            warnings: Vec::new(),
        }
    }

    struct MockLsp {
        available: bool,
    }

    impl LspService for MockLsp {
        fn name(&self) -> &'static str {
            "mock-code-scanner"
        }
        fn open_document(&self, _: &std::path::Path, _: LanguageId, _: &str) -> CoreResult<()> {
            Ok(())
        }
        fn format_document(&self, path: &std::path::Path, _: &str) -> CoreResult<String> {
            Err(CoreError::UnsupportedFormatting(
                LanguageId::builtin(path).unwrap_or(LanguageId::PlainText),
            ))
        }
        fn lint_document(&self, _: &std::path::Path, _: &str) -> CoreResult<Vec<Diagnostic>> {
            Ok(Vec::new())
        }
        fn code_scanner_status(&self) -> CodeScannerAvailability {
            CodeScannerAvailability {
                builtin_available: self.available,
                sdk_available: false,
                sdk_root: None,
                external_tool: None,
                external_available: false,
                warnings: Vec::new(),
            }
        }
        fn scan_code(
            &self,
            _request: &CodeScanRequest,
            _cancel: &AtomicBool,
        ) -> CoreResult<CodeScannerReport> {
            Ok(mock_report())
        }
    }

    struct Restore(open_deveco_core::AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    fn install(available: bool) -> Restore {
        let original = crate::services::app_services();
        let mut services = crate::services::test_services();
        services.lsp = Arc::new(MockLsp { available });
        set_app_services(services);
        Restore(original)
    }

    #[component]
    fn ScannerHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::seed_project_root(PathBuf::from("/tmp/open-deveco-codescanner"));
        view().size_full().flex_col().child(panel())
    }

    #[test]
    fn config_surfaces_availability_and_missing_sdk() -> Result<(), String> {
        let _restore = install(true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<ScannerHarness>());
        cfg.viewport = Size::new(px(900.), px(600.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.panel")?;
        app.press("id:codescanner.config")?;
        app.wait_for("id:codescanner.dialog")?;
        app.wait_for("The external SDK CodeScanner tool was not detected. The built-in static analyzer is active.")?;
        app.wait_for(
            "HarmonyOS SDK is not configured. API compliance checks use built-in rules only.",
        )?;
        app.press("id:codescanner.config.cancel")?;
        app.wait_for_gone("id:codescanner.dialog", std::time::Duration::from_secs(1))?;
        app.press("id:codescanner.config")?;
        app.wait_for("id:codescanner.dialog")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:codescanner.dialog", std::time::Duration::from_secs(1))
    }

    #[test]
    fn unavailable_backend_is_reported() -> Result<(), String> {
        let _restore = install(false);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<ScannerHarness>());
        cfg.viewport = Size::new(px(900.), px(600.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.panel")?;
        app.press("id:codescanner.scan")?;
        app.wait_for("CodeScanner backend is unavailable.")?;
        Ok(())
    }

    #[test]
    fn scan_groups_by_risk_and_shows_details_and_category_filter() -> Result<(), String> {
        let _restore = install(true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<ScannerHarness>());
        cfg.viewport = Size::new(px(1000.), px(640.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.panel")?;
        app.press("id:codescanner.scan")?;
        app.wait_for("id:codescanner.risk.high")?;
        app.wait_for("id:codescanner.risk.medium")?;
        app.press("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.details")?;
        app.wait_for("id:codescanner.source")?;
        app.wait_for("id:codescanner.fix")?;
        app.press("id:codescanner.filter.security")?;
        app.wait_for_gone(
            "id:codescanner.finding.1",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:codescanner.finding.0")
    }

    #[test]
    fn severity_filter_preserves_category_clears_stale_detail_and_all_restores()
    -> Result<(), String> {
        let _restore = install(true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<ScannerHarness>());
        cfg.viewport = Size::new(px(1000.), px(640.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.panel")?;
        app.press("id:codescanner.scan")?;
        app.wait_for("id:codescanner.risk.high")?;
        app.wait_for("id:codescanner.risk.medium")?;
        assert!(app.screen().selected("id:codescanner.severity.all")?);

        app.press("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.details")?;

        // Fatal has no findings: the empty result must clear the old selection and detail.
        app.press("id:codescanner.severity.fatal")?;
        app.wait_for("No findings match the current filters.")?;
        app.wait_for_gone("id:codescanner.details", std::time::Duration::from_secs(1))?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("Select a finding to inspect its details.")?;
        assert!(app.screen().selected("id:codescanner.severity.fatal")?);
        assert!(!app.screen().selected("id:codescanner.severity.all")?);

        app.press("id:codescanner.severity.error")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for_gone(
            "id:codescanner.finding.1",
            std::time::Duration::from_secs(1),
        )?;
        assert!(app.screen().selected("id:codescanner.severity.error")?);

        app.press("id:codescanner.severity.warn")?;
        app.wait_for("id:codescanner.finding.1")?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;

        app.press("id:codescanner.severity.all")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.finding.1")?;

        // Severity switching keeps the category filter; an empty intersection clears detail.
        app.press("id:codescanner.filter.security")?;
        app.wait_for_gone(
            "id:codescanner.finding.1",
            std::time::Duration::from_secs(1),
        )?;
        app.press("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.details")?;
        app.press("id:codescanner.severity.warn")?;
        app.wait_for("No findings match the current filters.")?;
        app.wait_for_gone("id:codescanner.details", std::time::Duration::from_secs(1))?;
        assert!(app.screen().selected("id:codescanner.filter.security")?);
        assert!(app.screen().selected("id:codescanner.severity.warn")?);

        // All restores the full set under the preserved category filter.
        app.press("id:codescanner.severity.all")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for_gone(
            "id:codescanner.finding.1",
            std::time::Duration::from_secs(1),
        )?;
        assert!(app.screen().selected("id:codescanner.filter.security")?);

        app.press("id:codescanner.filter.all")?;
        app.wait_for("id:codescanner.finding.1")
    }

    #[component]
    fn SeverityResultsHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::seed_project_root(PathBuf::from("/tmp/open-deveco-codescanner"));
        state().set(State {
            report: Some(Arc::new(mock_report())),
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(text_field().auto_focus(true).test_id("codescanner.before"))
            .child(results_list())
    }

    #[test]
    fn severity_filter_is_keyboard_accessible_and_escape_returns_to_all() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SeverityResultsHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(900.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.severity.all")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.finding.1")?;

        app.type_text("id:codescanner.before", "x")?;
        app.press_key("tab")?;
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("No findings match the current filters.")?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;
        assert!(app.screen().selected("id:codescanner.severity.fatal")?);

        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for_gone(
            "id:codescanner.finding.1",
            std::time::Duration::from_secs(1),
        )?;
        assert!(app.screen().selected("id:codescanner.severity.error")?);

        // Escape cancels the severity filter, returns to All and restores every finding.
        app.press_key("escape")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.finding.1")?;
        assert!(app.screen().selected("id:codescanner.severity.all")?);
        assert!(!app.screen().selected("id:codescanner.severity.error")?);

        // Focus returns to All; Tab advances to Fatal, Error and Warn, which Return activates.
        app.press_key("tab")?;
        app.press_key("tab")?;
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:codescanner.finding.1")?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;
        assert!(app.screen().selected("id:codescanner.severity.warn")?);
        Ok(())
    }
}
