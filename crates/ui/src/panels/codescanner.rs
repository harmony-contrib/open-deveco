//! Docked CodeScanner tool window: configuration, scan execution and results.
use crate::{
    controls::{
        button, hint_tooltip, icon_button, icon_menu, labeled_checkbox, lucide_icon, menu_action,
        modal_shell, popup, primary_button, scope_chip, secondary_button, spinner_icon,
        state_checkbox, text_field,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    services::app_services,
    store::{self, BottomTab},
};
use nsh_base::{ButtonElement, theme};
use nsh_core::{RevealOptions, ScrollAlignment, file_dialog::SaveDialog, prelude::*};
use open_deveco_core::{
    CodeScanRequest, CodeScanRisk, CodeScannerAvailability, CodeScannerCategory, CodeScannerConfig,
    CodeScannerFinding, CodeScannerFormat, CodeScannerReport, CodeScannerSeverity,
    CodeScannerTrace, CodeScannerTraceStep, FileEdit, TextEdit, TextPosition, TextRange,
    WorkspaceEdit,
};
use std::{
    cell::RefCell,
    cmp::Ordering as CmpOrdering,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum ScannerSortField {
    #[default]
    Severity,
    File,
    Rule,
}

impl ScannerSortField {
    const ALL: [Self; 3] = [Self::Severity, Self::File, Self::Rule];

    fn id(self) -> &'static str {
        match self {
            Self::Severity => "severity",
            Self::File => "file",
            Self::Rule => "rule",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Severity => "codescanner.severity",
            Self::File => "codescanner.sort_file",
            Self::Rule => "codescanner.sort_rule",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Severity => 0,
            Self::File => 1,
            Self::Rule => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum SortDirection {
    Ascending,
    #[default]
    Descending,
}

impl SortDirection {
    fn toggled(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }

    fn is_ascending(self) -> bool {
        self == Self::Ascending
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Ascending => "codescanner.sort_ascending",
            Self::Descending => "codescanner.sort_descending",
        }
    }
}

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
    /// Explicit scene selection. `None` shows every scene in the report and
    /// `Some(empty)` shows none; stale scenes are pruned on report changes.
    scene: Option<BTreeSet<String>>,
    scene_open: bool,
    sort_field: ScannerSortField,
    sort_direction: SortDirection,
    sort_open: bool,
    by_rule: bool,
    collapsed: BTreeSet<CodeScanRisk>,
    /// Rule groups collapsed in the By Rule view. Stale rules are pruned
    /// whenever a new report is installed.
    collapsed_rules: BTreeSet<String>,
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
            scene: None,
            scene_open: false,
            sort_field: ScannerSortField::default(),
            sort_direction: SortDirection::default(),
            sort_open: false,
            by_rule: false,
            collapsed: BTreeSet::new(),
            collapsed_rules: BTreeSet::new(),
        }
    }
}

fn state() -> Signal<State> {
    crate::projects::local::<State>()
}

#[derive(Clone, Default)]
struct FocusRule(Option<String>);

fn focus_rule() -> Signal<FocusRule> {
    crate::projects::local::<FocusRule>()
}

#[derive(Default)]
struct FindingAnchors(RefCell<BTreeMap<usize, ElementRef>>);

#[derive(Default)]
struct TraceAnchors(RefCell<BTreeMap<usize, ElementRef>>);

#[derive(Clone, Default)]
struct EscapeFocus {
    filters: bool,
    trace: bool,
}

fn escape_focus() -> Signal<EscapeFocus> {
    crate::projects::local::<EscapeFocus>()
}

#[derive(Default)]
struct ConfigTrigger(Option<ElementRef>);

fn config_trigger() -> Signal<ConfigTrigger> {
    crate::projects::local::<ConfigTrigger>()
}

fn focus_config_trigger() {
    if let Some(anchor) = config_trigger().with_untracked(|t| t.0) {
        crate::projects::after_render(move || anchor.focus());
    }
}

fn focus_editor() {
    crate::projects::after_render(|| {
        crate::plugins::EditorTarget::active().focus_source();
    });
}

fn finding_anchors() -> Signal<FindingAnchors> {
    crate::projects::local::<FindingAnchors>()
}

fn trace_anchors() -> Signal<TraceAnchors> {
    crate::projects::local::<TraceAnchors>()
}

thread_local! {
    static TRACE_FOCUS_REQUEST: std::cell::RefCell<Option<usize>> =
        const { std::cell::RefCell::new(None) };
}

fn request_trace_focus(index: usize) {
    TRACE_FOCUS_REQUEST.with(|focus| *focus.borrow_mut() = Some(index));
}

fn take_trace_focus_request(index: usize) -> bool {
    TRACE_FOCUS_REQUEST.with(|focus| {
        let mut focus = focus.borrow_mut();
        if *focus == Some(index) {
            *focus = None;
            true
        } else {
            false
        }
    })
}

fn register_finding_anchor(index: usize, anchor: ElementRef) {
    finding_anchors().with_untracked(|anchors| {
        anchors.0.borrow_mut().insert(index, anchor);
    });
}

fn clear_finding_anchors() {
    finding_anchors().with_untracked(|anchors| anchors.0.borrow_mut().clear());
}

fn focus_finding_anchor(index: usize) {
    finding_anchors().with_untracked(|anchors| {
        if let Some(anchor) = anchors.0.borrow().get(&index).copied() {
            anchor.focus();
        }
    });
}

fn clear_trace_anchors() {
    trace_anchors().with_untracked(|anchors| anchors.0.borrow_mut().clear());
}

fn focus_trace_step(index: usize) {
    trace_anchors().with_untracked(|anchors| {
        if let Some(anchor) = anchors.0.borrow().get(&index).copied() {
            anchor.focus();
        }
    });
}

fn select_finding(index: usize) {
    state().update(|s| s.selected = Some(index));
    crate::projects::after_render(move || focus_finding_anchor(index));
}

fn move_finding_selection(index: usize) {
    select_finding(index);
}

fn enter_trace_from_finding(index: usize) {
    request_trace_focus(0);
    state().update(|s| s.selected = Some(index));
    crate::projects::after_render(|| focus_trace_step(0));
}

fn focus_selected_finding() {
    if let Some(index) = state().with_untracked(|s| s.selected) {
        focus_finding_anchor(index);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TraceLocation {
    file: PathBuf,
    display: String,
}

/// Resolves an engine-reported trace path against the report root (falling
/// back to the project root) and keeps the displayed path accurate for files
/// both inside and outside the project.
fn trace_location(report_root: &Path, project_root: &Path, reported: &Path) -> TraceLocation {
    let root = if report_root.as_os_str().is_empty() {
        project_root
    } else {
        report_root
    };
    let file = if reported.is_absolute() || root.as_os_str().is_empty() {
        reported.to_path_buf()
    } else {
        root.join(reported)
    };
    let display = if root.as_os_str().is_empty() {
        reported.to_string_lossy().replace('\\', "/")
    } else {
        file.strip_prefix(root)
            .ok()
            .filter(|relative| !relative.as_os_str().is_empty())
            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| file.to_string_lossy().replace('\\', "/"))
    };
    TraceLocation { file, display }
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

/// DevEco's scene filter groups results by rule set. The built-in scanner
/// encodes that set before the first `/` (for example `security/plaintext-http`);
/// rules without a group form a scene of their own.
fn scene_of(finding: &CodeScannerFinding) -> &str {
    match finding.rule.split_once('/') {
        Some((group, _)) if !group.is_empty() => group,
        _ => finding.rule.as_str(),
    }
}

fn report_scenes(report: &CodeScannerReport) -> BTreeSet<String> {
    report
        .findings
        .iter()
        .map(scene_of)
        .filter(|scene| !scene.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Normalizes a scene selection against the report: stale scenes are
/// dropped, all scenes means no restriction (`None`) and an explicit empty
/// set stays empty so clearing the last scene shows an empty result.
fn effective_scene_filter(
    report: &CodeScannerReport,
    selected: &Option<BTreeSet<String>>,
) -> Option<BTreeSet<String>> {
    let selected = selected.as_ref()?;
    if selected.is_empty() {
        return Some(BTreeSet::new());
    }
    let available = report_scenes(report);
    let kept: BTreeSet<String> = selected
        .iter()
        .filter(|scene| available.contains(*scene))
        .cloned()
        .collect();
    if kept.is_empty() || kept.len() == available.len() {
        None
    } else {
        Some(kept)
    }
}

fn normalize_scene_selection(state: &mut State) {
    let normalized = {
        let Some(report) = state.report.as_ref() else {
            return;
        };
        effective_scene_filter(report, &state.scene)
    };
    if state.scene != normalized {
        state.scene = normalized;
    }
}

fn report_rules(report: &CodeScannerReport) -> BTreeSet<String> {
    report
        .findings
        .iter()
        .map(|finding| finding.rule.clone())
        .collect()
}

/// Drops collapsed rule groups that no longer exist in the installed report.
fn normalize_collapsed_rules(state: &mut State) {
    let Some(report) = state.report.as_ref() else {
        state.collapsed_rules.clear();
        return;
    };
    let available = report_rules(report);
    state
        .collapsed_rules
        .retain(|rule| available.contains(rule));
}

fn toggle_collapsed_rule(state: &mut State, rule: &str) {
    if !state.collapsed_rules.remove(rule) {
        state.collapsed_rules.insert(rule.to_owned());
    }
}

fn install_report(state: &mut State, report: CodeScannerReport) {
    state.report = Some(Arc::new(report));
    state.selected = None;
    state.scene_open = false;
    state.sort_open = false;
    normalize_scene_selection(state);
    normalize_collapsed_rules(state);
    clear_hidden_selection(state);
}

fn matches_filters(
    finding: &CodeScannerFinding,
    category: Option<CodeScannerCategory>,
    severity: Option<CodeScannerSeverity>,
    scenes: Option<&BTreeSet<String>>,
) -> bool {
    category.is_none_or(|category| finding.category == category)
        && severity.is_none_or(|severity| finding.risk.severity() == severity)
        && scenes.is_none_or(|scenes| scenes.contains(scene_of(finding)))
}

fn severity_rank(risk: CodeScanRisk) -> u8 {
    match risk {
        CodeScanRisk::Critical => 4,
        CodeScanRisk::High => 3,
        CodeScanRisk::Medium => 2,
        CodeScanRisk::Low => 1,
    }
}

/// DevEco orders files by their file name first, then by the full path.
fn file_name_cmp(a: &CodeScannerFinding, b: &CodeScannerFinding) -> CmpOrdering {
    let a_name = a
        .file
        .file_name()
        .unwrap_or(a.file.as_os_str())
        .to_string_lossy();
    let b_name = b
        .file
        .file_name()
        .unwrap_or(b.file.as_os_str())
        .to_string_lossy();
    a_name.cmp(&b_name).then_with(|| a.file.cmp(&b.file))
}

/// Compares two findings for the active sort. The direction only reverses the
/// primary key; tie-breakers remain ascending and deterministic so equal keys
/// keep a stable order across direction changes.
fn compare_findings(
    a_index: usize,
    a: &CodeScannerFinding,
    b_index: usize,
    b: &CodeScannerFinding,
    field: ScannerSortField,
    direction: SortDirection,
) -> CmpOrdering {
    let primary = match field {
        ScannerSortField::Severity => severity_rank(a.risk).cmp(&severity_rank(b.risk)),
        ScannerSortField::File => file_name_cmp(a, b),
        ScannerSortField::Rule => a.rule.cmp(&b.rule),
    };
    let directed = match direction {
        SortDirection::Ascending => primary,
        SortDirection::Descending => primary.reverse(),
    };
    if directed != CmpOrdering::Equal {
        return directed;
    }
    let tie = match field {
        ScannerSortField::File => a
            .line
            .cmp(&b.line)
            .then_with(|| a.column.cmp(&b.column))
            .then_with(|| severity_rank(b.risk).cmp(&severity_rank(a.risk)))
            .then_with(|| a.rule.cmp(&b.rule)),
        ScannerSortField::Severity | ScannerSortField::Rule => file_name_cmp(a, b)
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.column.cmp(&b.column))
            .then_with(|| severity_rank(b.risk).cmp(&severity_rank(a.risk)))
            .then_with(|| a.rule.cmp(&b.rule)),
    };
    tie.then_with(|| a_index.cmp(&b_index))
}

fn visible_indices(
    report: &CodeScannerReport,
    category: Option<CodeScannerCategory>,
    severity: Option<CodeScannerSeverity>,
    scenes: Option<&BTreeSet<String>>,
) -> Vec<usize> {
    report
        .findings
        .iter()
        .enumerate()
        .filter(|(_, finding)| matches_filters(finding, category, severity, scenes))
        .map(|(index, _)| index)
        .collect()
}

fn sort_indices(
    report: &CodeScannerReport,
    indices: &mut [usize],
    field: ScannerSortField,
    direction: SortDirection,
) {
    indices.sort_by(|&a, &b| {
        compare_findings(
            a,
            &report.findings[a],
            b,
            &report.findings[b],
            field,
            direction,
        )
    });
}

fn sorted_visible_indices(
    report: &CodeScannerReport,
    category: Option<CodeScannerCategory>,
    severity: Option<CodeScannerSeverity>,
    scenes: Option<&BTreeSet<String>>,
    field: ScannerSortField,
    direction: SortDirection,
) -> Vec<usize> {
    let mut indices = visible_indices(report, category, severity, scenes);
    sort_indices(report, &mut indices, field, direction);
    indices
}

fn risk_group_order(direction: SortDirection) -> Vec<CodeScanRisk> {
    let mut risks = CodeScanRisk::ALL.to_vec();
    if direction.is_ascending() {
        risks.reverse();
    }
    risks
}

/// Groups already-sorted visible findings by rule. Group order follows the
/// rule ID in the active sort direction while each group keeps the order of
/// the active sort field.
fn rule_groups(
    report: &CodeScannerReport,
    indices: &[usize],
    direction: SortDirection,
) -> Vec<(String, Vec<usize>)> {
    let mut grouped: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for &index in indices {
        grouped
            .entry(report.findings[index].rule.clone())
            .or_default()
            .push(index);
    }
    let mut groups: Vec<(String, Vec<usize>)> = grouped.into_iter().collect();
    if !direction.is_ascending() {
        groups.reverse();
    }
    groups
}

/// The rule group header shows the highest severity among the visible
/// findings in that group.
fn highest_group_risk(report: &CodeScannerReport, group: &[usize]) -> CodeScanRisk {
    group
        .iter()
        .map(|&index| report.findings[index].risk)
        .max_by_key(|risk| severity_rank(*risk))
        .unwrap_or(CodeScanRisk::Low)
}

/// Filtering must not leave the detail pane pointing at a hidden finding.
fn clear_hidden_selection(state: &mut State) {
    let Some(index) = state.selected else {
        return;
    };
    let visible = state.report.as_ref().is_some_and(|report| {
        let scenes = effective_scene_filter(report, &state.scene);
        report.findings.get(index).is_some_and(|finding| {
            matches_filters(finding, state.filter, state.severity, scenes.as_ref())
        })
    });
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

fn set_scene_open(open: bool) {
    if state().with_untracked(|s| s.scene_open) != open {
        state().update(|s| {
            s.scene_open = open;
            if open {
                s.sort_open = false;
            }
        });
    }
}

fn set_sort_open(open: bool) {
    if state().with_untracked(|s| s.sort_open) != open {
        state().update(|s| {
            s.sort_open = open;
            if open {
                s.scene_open = false;
            }
        });
    }
}

fn set_sort_field(field: ScannerSortField) {
    state().update(|s| {
        s.sort_field = field;
        s.sort_open = false;
    });
}

fn toggle_sort_direction() {
    state().update(|s| s.sort_direction = s.sort_direction.toggled());
}

fn set_by_rule(on: bool) {
    if state().with_untracked(|s| s.by_rule) != on {
        state().update(|s| s.by_rule = on);
    }
}

fn sort_field_label() -> SharedString {
    tr(state().with(|s| s.sort_field.label_key()))()
}

fn sort_direction_label() -> SharedString {
    tr(state().with(|s| s.sort_direction.label_key()))()
}

fn scene_filter_active() -> bool {
    state().with(|s| {
        let Some(report) = s.report.as_ref() else {
            return false;
        };
        effective_scene_filter(report, &s.scene).is_some()
    })
}

fn set_scene(scene: &str, on: bool) {
    state().update(|s| {
        let Some(report) = s.report.as_ref() else {
            return;
        };
        let available = report_scenes(report);
        if available.is_empty() {
            return;
        }
        let current = effective_scene_filter(report, &s.scene);
        let mut next = current.unwrap_or_else(|| available.clone());
        if on {
            next.insert(scene.to_owned());
        } else {
            next.remove(scene);
        }
        s.scene = if next.len() == available.len() {
            None
        } else {
            Some(next)
        };
        clear_hidden_selection(s);
    });
}

fn set_all_scenes(on: bool) {
    state().update(|s| {
        s.scene = if on { None } else { Some(BTreeSet::new()) };
        clear_hidden_selection(s);
    });
}

fn clear_scenes() {
    state().update(|s| {
        s.scene = None;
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
        s.scene_open = false;
        s.sort_open = false;
        s.error = None;
    });
}

fn close_config() {
    state().update(|s| s.config_open = false);
    focus_config_trigger();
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
    focus_config_trigger();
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
        state().update(|s| {
            s.report = None;
            s.selected = None;
            s.status = None;
            s.error = Some(nsh_core::t!("codescanner.no_project"));
        });
        return;
    }
    let config = state().with(|s| s.config.clone());
    if config.categories.is_empty() {
        state().update(|s| {
            s.report = None;
            s.selected = None;
            s.status = None;
            s.error = Some(nsh_core::t!("codescanner.choose_category"));
        });
        return;
    }
    let availability = refresh_availability();
    if !availability.builtin_available {
        state().update(|s| {
            s.report = None;
            s.selected = None;
            s.status = None;
            s.error = Some(nsh_core::t!("codescanner.unavailable"));
        });
        return;
    }
    let token = Arc::new(AtomicBool::new(false));
    let task_token = token.clone();
    let request = CodeScanRequest { root, config };
    state().update(|s| {
        s.busy = true;
        s.report = None;
        s.error = None;
        s.status = None;
        s.selected = None;
        s.scene_open = false;
        s.sort_open = false;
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
                        install_report(s, report);
                    }
                    Err(error) => {
                        s.selected = None;
                        s.error = Some(error);
                    }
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

fn open_trace_location(
    scanner: Signal<State>,
    owner: Option<Owner>,
    file: PathBuf,
    line: usize,
    column: usize,
    label: String,
) -> bool {
    let line = u32::try_from(line.max(1)).unwrap_or(u32::MAX);
    let column = u32::try_from(column.max(1)).unwrap_or(u32::MAX);
    let open = || store::try_open_diagnostic_location(file.clone(), line, column);
    let opened = match owner {
        Some(owner) if owner.is_live() => owner.run(open),
        Some(_) => false,
        None => open(),
    };
    if opened {
        if scanner.with_untracked(|s| s.error.is_some()) {
            scanner.update(|s| s.error = None);
        }
        true
    } else {
        let message = nsh_core::t!("codescanner.open_location_failed", path = label);
        scanner.update(|s| s.error = Some(message));
        false
    }
}

fn go_to(finding: &CodeScannerFinding) {
    let _ = open_trace_location(
        state(),
        None,
        finding.file.clone(),
        finding.line,
        finding.column,
        finding.file.display().to_string(),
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

fn setup_action_row(sdk_test_id: &'static str, config_test_id: Option<&'static str>) -> View {
    let mut actions = row().w_full().flex_wrap().gap_2().child(
        secondary_button(tr("codescanner.setup_sdk"), store::open_sdk_manager).test_id(sdk_test_id),
    );
    if let Some(config_id) = config_test_id {
        actions = actions
            .child(secondary_button(tr("codescanner.config"), open_config).test_id(config_id));
    }
    actions
}

fn availability_guidance(
    availability: Option<&CodeScannerAvailability>,
    sdk_test_id: &'static str,
    config_test_id: Option<&'static str>,
    show_builtin_ready: bool,
) -> View {
    let mut container = view().w_full().flex_col().gap_1();
    let Some(availability) = availability else {
        return container;
    };
    if !availability.builtin_available {
        return container.child(
            view()
                .test_id("codescanner.setup_guidance")
                .w_full()
                .p_2()
                .rounded(px(6.))
                .bg(|| crate::theme::warning().opacity(0.08))
                .border_1()
                .border_color(|| crate::theme::warning().opacity(0.45))
                .flex_col()
                .gap_1p5()
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap_1p5()
                        .child(lucide_icon(Lucide::TriangleExclamationPoint, 13., || {
                            color(crate::theme::warning())
                        }))
                        .child(
                            text(tr("codescanner.unavailable"))
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(|| theme().foreground),
                        ),
                )
                .child(hint("codescanner.setup_guidance"))
                .child(setup_action_row(sdk_test_id, config_test_id)),
        );
    }
    if show_builtin_ready {
        container = container.child(
            text(tr("codescanner.builtin_ready"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    if !availability.sdk_available {
        container = container.child(hint("codescanner.sdk_missing"));
    }
    if availability.external_available {
        container = container.child(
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
        container = container.child(hint("codescanner.external_missing"));
    }
    if !availability.sdk_available || !availability.external_available {
        container = container.child(setup_action_row(sdk_test_id, None));
    }
    container
}

fn availability_view(availability: Option<&CodeScannerAvailability>) -> View {
    availability_guidance(availability, "codescanner.config.setup_sdk", None, true)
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
        if state().with(|s| s.busy || s.report.is_none() || s.error.is_some()) {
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
    let cfg_anchor = element_ref();
    config_trigger().set(ConfigTrigger(Some(cfg_anchor)));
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
            .element_ref(&cfg_anchor)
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
    let availability = state().with(|s| s.availability.clone());
    if availability.is_some() {
        view = view.child(availability_guidance(
            availability.as_ref(),
            "codescanner.setup_sdk",
            Some("codescanner.setup_config"),
            false,
        ));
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
    filters_ref.on_focus_in(move || {
        focused.set(true);
        escape_focus().update(|e| e.filters = true);
    });
    filters_ref.on_focus_out(move || {
        focused.set(false);
        escape_focus().update(|e| e.filters = false);
    });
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
                    if crate::modals::is_open()
                        || state().with_untracked(|s| s.scene_open || s.sort_open)
                    {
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
        .child(scene_filter())
        .child(sort_bar())
}

fn scene_summary() -> SharedString {
    state().with(|s| {
        let Some(report) = s.report.as_ref() else {
            return tr("codescanner.scene_no_data")();
        };
        let available = report_scenes(report);
        if available.is_empty() {
            return tr("codescanner.scene_no_data")();
        }
        match effective_scene_filter(report, &s.scene) {
            None => tr("codescanner.scene_all")(),
            Some(selected) if selected.is_empty() => tr("codescanner.scene_none")(),
            Some(selected) => SharedString::from(nsh_core::t!(
                "codescanner.scene_selected",
                selected = selected.len(),
                total = available.len()
            )),
        }
    })
}

fn scene_all_status() -> nsh_core::Checked {
    state().with(|s| {
        let Some(report) = s.report.as_ref() else {
            return nsh_core::Checked::False;
        };
        let available = report_scenes(report);
        if available.is_empty() {
            return nsh_core::Checked::False;
        }
        match effective_scene_filter(report, &s.scene) {
            None => nsh_core::Checked::True,
            Some(selected) if selected.is_empty() => nsh_core::Checked::False,
            Some(selected) if selected.len() == available.len() => nsh_core::Checked::True,
            Some(_) => nsh_core::Checked::Mixed,
        }
    })
}

fn scene_menu_content(first: ElementRef) -> View {
    let report = state().with(|s| s.report.clone());
    let Some(report) = report else {
        return view()
            .test_id("codescanner.scene.empty")
            .w(px(240.))
            .p_2()
            .child(hint("codescanner.scene_empty"));
    };
    let scenes = report_scenes(&report);
    if scenes.is_empty() {
        return view()
            .test_id("codescanner.scene.empty")
            .w(px(240.))
            .p_2()
            .child(hint("codescanner.scene_empty"));
    }
    let mut list = view().w(px(240.)).flex_col().gap_1().p_1();
    list = list.child(
        state_checkbox(
            tr("codescanner.scene_select_all"),
            scene_all_status,
            || false,
            set_all_scenes,
        )
        .test_id("codescanner.scene.all")
        .element_ref(&first),
    );
    for scene in scenes {
        let label = scene.clone();
        let checked_key = scene.clone();
        let toggle_key = scene.clone();
        let checked = move || {
            state().with(|s| {
                let Some(report) = s.report.as_ref() else {
                    return false;
                };
                effective_scene_filter(report, &s.scene)
                    .is_none_or(|selected| selected.contains(&checked_key))
            })
        };
        list = list.child(
            labeled_checkbox(
                move || SharedString::from(label.clone()),
                checked,
                move |on| set_scene(&toggle_key, on),
            )
            .test_id(&format!("codescanner.scene.{scene}")),
        );
    }
    let footer = row()
        .w_full()
        .justify_end()
        .pt_1()
        .border_t_1()
        .border_color(|| theme().border)
        .child(
            secondary_button(tr("codescanner.scene_clear"), clear_scenes)
                .test_id("codescanner.scene.clear")
                .disabled(move || !scene_filter_active()),
        );
    list.test_id("codescanner.scene.menu").child(footer)
}

fn scene_dropdown() -> impl IntoElement {
    let trigger_ref = element_ref();
    let first = element_ref();
    let trigger_focused = signal(false);
    trigger_ref.on_focus_in(move || trigger_focused.set(true));
    trigger_ref.on_focus_out(move || trigger_focused.set(false));
    effect(move || {
        if trigger_focused.get() {
            nsh_core::element::on_key_with(
                "down",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    for_focus: true,
                    ..Default::default()
                },
                move |_| set_scene_open(true),
            );
        }
    });
    let active = computed(scene_filter_active);
    let trigger = button()
        .element_ref(&trigger_ref)
        .test_id("codescanner.scene")
        .accessibility_label(move || {
            SharedString::from(format!(
                "{}: {}",
                tr("codescanner.filter_scene")(),
                scene_summary()
            ))
        })
        .selected(move || active.get())
        .focusable(true)
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .h(px(24.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded(move || theme().radius)
        .bg(move || {
            if active.get() {
                theme().sidebar_primary
            } else {
                theme().muted
            }
        })
        .border_1()
        .border_color(move || {
            if active.get() {
                theme().ring
            } else {
                theme().border
            }
        })
        .hover(|s| s.bg(|| theme().accent))
        .child(
            text(scene_summary)
                .max_w(px(150.))
                .truncate()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().foreground),
        )
        .child(lucide_icon(Lucide::ChevronDown, 12., || {
            color(theme().muted_foreground)
        }));
    popup(Placement::Bottom)
        .align(Align::Start)
        .open(move || Some(state().with(|s| s.scene_open)))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(open, _) = event {
                set_scene_open(*open);
            }
        })
        .on_open(move || first.focus())
        .trigger(trigger)
        .child(when(
            move || state().with(|s| s.scene_open),
            move || scene_menu_content(first),
        ))
}

fn scene_filter() -> View {
    row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(filter_label("codescanner.filter_scene"))
        .child(scene_dropdown())
}

fn move_sort_focus(cursor: Signal<usize>, refs: [ElementRef; 3], delta: isize) {
    let len = refs.len() as isize;
    let index = (cursor.get_untracked() as isize + delta).rem_euclid(len) as usize;
    focus_sort_option(cursor, refs, index);
}

fn focus_sort_option(cursor: Signal<usize>, refs: [ElementRef; 3], index: usize) {
    cursor.set(index);
    refs[index].focus();
}

fn sort_menu_content(
    trigger: ElementRef,
    option_refs: [ElementRef; 3],
    cursor: Signal<usize>,
) -> View {
    crate::controls::popup_key("down", move || move_sort_focus(cursor, option_refs, 1));
    crate::controls::popup_key("up", move || move_sort_focus(cursor, option_refs, -1));
    crate::controls::popup_key("home", move || focus_sort_option(cursor, option_refs, 0));
    crate::controls::popup_key("end", move || {
        focus_sort_option(cursor, option_refs, option_refs.len() - 1);
    });
    let mut list = view()
        .test_id("codescanner.sort.menu")
        .w(px(160.))
        .flex_col()
        .gap_0p5()
        .p_1();
    for (index, field) in ScannerSortField::ALL.into_iter().enumerate() {
        let active = move || state().with(|s| s.sort_field == field);
        list = list.child(
            button()
                .element_ref(&option_refs[index])
                .test_id(&format!("codescanner.sort.{}", field.id()))
                .w_full()
                .h(px(28.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_2()
                .rounded(px(4.))
                .selected(active)
                .style_when(active, |style| style.bg(|| theme().sidebar_accent))
                .hover(|style| style.bg(|| theme().accent))
                .focusable(true)
                .focus_visible(|style| style.outline(px(2.)).outline_color(|| theme().ring))
                .accessibility_label(tr(field.label_key()))
                .on_press(move || {
                    set_sort_field(field);
                    nsh_core::element::after_render(move || trigger.focus());
                })
                .child(
                    view()
                        .w(px(14.))
                        .h(px(14.))
                        .items_center()
                        .justify_center()
                        .child(when(active, move || {
                            lucide_icon(Lucide::Check, 13., || color(theme().ring))
                        })),
                )
                .child(
                    text(tr(field.label_key()))
                        .text_size(px(13.))
                        .text_color(|| theme().foreground),
                ),
        );
    }
    list
}

fn sort_field_dropdown() -> impl IntoElement {
    let trigger_ref = element_ref();
    let option_refs = [element_ref(), element_ref(), element_ref()];
    let cursor = signal(0usize);
    for (index, option_ref) in option_refs.iter().enumerate() {
        option_ref.on_focus_in(move || cursor.set(index));
    }
    let trigger_focused = signal(false);
    trigger_ref.on_focus_in(move || trigger_focused.set(true));
    trigger_ref.on_focus_out(move || trigger_focused.set(false));
    effect(move || {
        if trigger_focused.get() {
            for key in ["down", "up"] {
                nsh_core::element::on_key_with(
                    key,
                    nsh_core::element::KeyOptions {
                        when: nsh_core::keymap::When::Always,
                        for_focus: true,
                        ..Default::default()
                    },
                    move |_| set_sort_open(true),
                );
            }
        }
    });
    let trigger = button()
        .element_ref(&trigger_ref)
        .test_id("codescanner.sort")
        .accessibility_label(move || {
            SharedString::from(format!(
                "{} {}",
                tr("codescanner.sort")(),
                sort_field_label()
            ))
        })
        .focusable(true)
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .h(px(24.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded(move || theme().radius)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(|| theme().accent))
        .child(
            text(sort_field_label)
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().foreground),
        )
        .child(lucide_icon(Lucide::ChevronDown, 12., || {
            color(theme().muted_foreground)
        }));
    popup(Placement::Bottom)
        .align(Align::Start)
        .open(move || Some(state().with(|s| s.sort_open)))
        .on_open_change(move |event: &nsh_base::PopoverEvent| {
            if let nsh_base::PopoverEvent::OpenChange(open, _) = event {
                set_sort_open(*open);
            }
        })
        .on_open(move || {
            let index = state().with_untracked(|s| s.sort_field.index());
            cursor.set(index);
            option_refs[index].focus();
        })
        .trigger(trigger)
        .child(when(
            move || state().with(|s| s.sort_open),
            move || sort_menu_content(trigger_ref, option_refs, cursor),
        ))
}

fn sort_direction_button() -> impl IntoElement {
    button()
        .test_id("codescanner.sort.direction")
        .accessibility_label(sort_direction_label)
        .tooltip(hint_tooltip(sort_direction_label))
        .focusable(true)
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .h(px(24.))
        .w(px(26.))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || theme().muted)
        .border_1()
        .border_color(move || theme().border)
        .hover(|s| s.bg(|| theme().accent))
        .cursor_pointer()
        .on_press(toggle_sort_direction)
        .child(lucide_icon(
            move || {
                if state().with(|s| s.sort_direction.is_ascending()) {
                    Lucide::ArrowUp
                } else {
                    Lucide::ArrowDown
                }
            },
            13.,
            || color(theme().foreground),
        ))
}

fn by_rule_switch() -> impl IntoElement {
    nsh_base::switch()
        .checked(|| state().with(|s| s.by_rule))
        .accessibility_label(tr("codescanner.by_rule"))
        .on_change(|on: &bool| set_by_rule(*on))
        .test_id("codescanner.by_rule")
        .flex_row()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .track_class("w-9 h-5 rounded-full bg-input checked:bg-primary p-0.5")
        .thumb_class("w-4 h-4 rounded-full bg-white checked:translate-x-4")
        .child(
            text(tr("codescanner.by_rule"))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(|| theme().foreground),
        )
}

fn sort_bar() -> View {
    row()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(filter_label("codescanner.sort"))
        .child(sort_field_dropdown())
        .child(sort_direction_button())
        .child(by_rule_switch())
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

fn rule_header(
    rule: &str,
    severity: CodeScannerSeverity,
    count: usize,
    collapsed: bool,
) -> impl IntoElement {
    let anchor = element_ref();
    let toggled = rule.to_owned();
    let refocus = focus_rule().with_untracked(|request| request.0.as_deref() == Some(rule));
    if refocus {
        crate::projects::after_render(move || {
            focus_rule().update(|request| request.0 = None);
            anchor.focus();
        });
    }
    let severity_text = tr(severity_key(severity))();
    let label = SharedString::from(format!("{rule} · {severity_text} ({count})"));
    let test_id = format!("codescanner.rule.{rule}");
    button()
        .element_ref(&anchor)
        .w_full()
        .h(px(26.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .focusable(true)
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .expanded(move || Some(!collapsed))
        .on_press(move || {
            focus_rule().update(|request| request.0 = Some(toggled.clone()));
            state().update(|s| toggle_collapsed_rule(s, &toggled));
        })
        .test_id(&test_id)
        .accessibility_label(label)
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
            text(SharedString::from(rule.to_owned()))
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(|| theme().foreground),
        )
        .child(
            text(severity_text)
                .text_size(px(11.))
                .text_color(move || match severity {
                    CodeScannerSeverity::Fatal | CodeScannerSeverity::Error => theme().destructive,
                    CodeScannerSeverity::Warn => theme().ring,
                }),
        )
        .child(
            text(SharedString::from(format!("({count})")))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
        )
}

#[derive(Clone, Copy, Debug, Default)]
struct FindingNav {
    prev: Option<usize>,
    next: Option<usize>,
    first: Option<usize>,
    last: Option<usize>,
}

fn finding_navigation(display_order: &[usize]) -> BTreeMap<usize, FindingNav> {
    let first = display_order.first().copied();
    let last = display_order.last().copied();
    display_order
        .iter()
        .enumerate()
        .map(|(position, &index)| {
            (
                index,
                FindingNav {
                    prev: position
                        .checked_sub(1)
                        .and_then(|previous| display_order.get(previous).copied()),
                    next: display_order.get(position + 1).copied(),
                    first,
                    last,
                },
            )
        })
        .collect()
}

fn finding_row(report: &CodeScannerReport, index: usize, nav: FindingNav) -> impl IntoElement {
    let finding = report.findings[index].clone();
    let risk = finding.risk;
    let has_trace = finding.reported_trace().is_some();
    let anchor = element_ref();
    register_finding_anchor(index, anchor);
    let focused = signal(false);
    anchor.on_focus_in(move || {
        focused.set(true);
        anchor.reveal(RevealOptions::default().vertical(ScrollAlignment::Nearest));
    });
    anchor.on_focus_out(move || {
        focused.set(false);
    });
    effect(move || {
        if !focused.get() {
            return;
        }
        let opts = nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            for_focus: true,
            repeat: true,
            ..Default::default()
        };
        for (key, target) in [
            ("up", nav.prev),
            ("down", nav.next),
            ("home", nav.first),
            ("end", nav.last),
        ] {
            let Some(target) = target else {
                continue;
            };
            nsh_core::element::on_key_with(key, opts, move |_| move_finding_selection(target));
        }
        nsh_core::element::on_key_with(
            "right",
            nsh_core::element::KeyOptions {
                when: nsh_core::keymap::When::Always,
                for_focus: true,
                ..Default::default()
            },
            move |_| {
                if has_trace {
                    enter_trace_from_finding(index);
                } else {
                    select_finding(index);
                }
            },
        );
    });
    let selected = move || state().with(|s| s.selected == Some(index));
    let file = finding
        .file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| finding.file.display().to_string());
    let location = format!("{file}:{}:{}", finding.line, finding.column);
    button()
        .element_ref(&anchor)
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
        .focusable(true)
        .focus_visible(|style| style.outline(px(2.)).outline_color(|| theme().ring))
        .on_press_down(move || anchor.focus())
        .on_press(move || select_finding(index))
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

fn results_body() -> impl IntoElement {
    dynamic(|| {
        let (report, availability, has_error, busy) = state().with(|s| {
            (
                s.report.clone(),
                s.availability.clone(),
                s.error.is_some(),
                s.busy,
            )
        });
        let Some(report) = report else {
            clear_finding_anchors();
            if busy {
                return view()
                    .p_3()
                    .child(hint("codescanner.running"))
                    .into_element();
            }
            if availability.as_ref().is_some_and(|a| !a.builtin_available) {
                return view()
                    .p_3()
                    .test_id("codescanner.no_engine")
                    .child(hint("codescanner.setup_guidance"))
                    .into_element();
            }
            if has_error {
                return view()
                    .p_3()
                    .test_id("codescanner.scan_incomplete")
                    .child(hint("codescanner.scan_incomplete"))
                    .into_element();
            }
            return view().p_3().child(hint("codescanner.idle")).into_element();
        };
        if report.findings.is_empty() && !has_error && !busy {
            clear_finding_anchors();
            return view()
                .p_3()
                .flex_col()
                .gap_1()
                .test_id("codescanner.clean")
                .child(hint("codescanner.clean_report"))
                .child(hint("codescanner.empty"))
                .into_element();
        }
        let (
            filter,
            severity,
            selected_scenes,
            sort_field,
            sort_direction,
            by_rule,
            collapsed_rules,
            collapsed_risks,
        ) = state().with(|s| {
            (
                s.filter,
                s.severity,
                s.scene.clone(),
                s.sort_field,
                s.sort_direction,
                s.by_rule,
                s.collapsed_rules.clone(),
                s.collapsed.clone(),
            )
        });
        let scenes = effective_scene_filter(&report, &selected_scenes);
        let indices = sorted_visible_indices(
            &report,
            filter,
            severity,
            scenes.as_ref(),
            sort_field,
            sort_direction,
        );
        let groups = by_rule.then(|| rule_groups(&report, &indices, sort_direction));
        let display_order: Vec<usize> = if let Some(groups) = &groups {
            groups
                .iter()
                .filter(|(rule, _)| !collapsed_rules.contains(rule))
                .flat_map(|(_, group)| group.iter().copied())
                .collect()
        } else if sort_field == ScannerSortField::Severity {
            risk_group_order(sort_direction)
                .into_iter()
                .filter(|risk| !collapsed_risks.contains(risk))
                .flat_map(|risk| {
                    let report = Arc::clone(&report);
                    indices
                        .iter()
                        .copied()
                        .filter(move |&index| report.findings[index].risk == risk)
                })
                .collect()
        } else {
            indices.clone()
        };
        let navigation = finding_navigation(&display_order);
        clear_finding_anchors();
        let mut body = view().w_full().flex_col().gap_1();
        let mut any = false;
        if let Some(groups) = groups {
            for (rule, group) in groups {
                any = true;
                let risk = highest_group_risk(&report, &group);
                let collapsed = collapsed_rules.contains(&rule);
                body = body.child(rule_header(&rule, risk.severity(), group.len(), collapsed));
                if !collapsed {
                    for index in group {
                        body = body.child(finding_row(
                            &report,
                            index,
                            navigation.get(&index).copied().unwrap_or_default(),
                        ));
                    }
                }
            }
        } else if sort_field == ScannerSortField::Severity {
            for risk in risk_group_order(sort_direction) {
                let group: Vec<usize> = indices
                    .iter()
                    .copied()
                    .filter(|&index| report.findings[index].risk == risk)
                    .collect();
                if group.is_empty() {
                    continue;
                }
                any = true;
                let collapsed = collapsed_risks.contains(&risk);
                body = body.child(risk_header(risk, group.len(), collapsed));
                if !collapsed {
                    for index in group {
                        body = body.child(finding_row(
                            &report,
                            index,
                            navigation.get(&index).copied().unwrap_or_default(),
                        ));
                    }
                }
            }
        } else {
            for &index in &indices {
                any = true;
                body = body.child(finding_row(
                    &report,
                    index,
                    navigation.get(&index).copied().unwrap_or_default(),
                ));
            }
        }
        if !any {
            body = body.child(view().p_3().child(hint("codescanner.empty")));
        }
        body.into_element()
    })
}

fn results_list() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(filters())
        .child(results_body())
}

fn trace_header(count: Option<usize>) -> View {
    let mut header = row()
        .w_full()
        .items_center()
        .gap_1p5()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(|| theme().border)
        .test_id("codescanner.trace.header");
    header = header
        .child(lucide_icon(Lucide::Waypoints, 14., || color(theme().ring)))
        .child(
            text(tr("codescanner.trace_title"))
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        );
    if let Some(count) = count {
        header = header.child(
            view()
                .test_id("codescanner.trace.count")
                .accessible(true)
                .label(SharedString::from(count.to_string()))
                .min_w(px(18.))
                .h(px(16.))
                .px_1()
                .flex_row()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(|| theme().ring.opacity(0.14))
                .child(
                    text(SharedString::from(count.to_string()))
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(|| theme().ring),
                ),
        );
    }
    header
}

fn trace_section(
    report: &CodeScannerReport,
    project_root: &Path,
    trace: Option<&CodeScannerTrace>,
) -> View {
    clear_trace_anchors();
    let Some(trace) = trace else {
        return view().w_full().test_id("codescanner.trace.missing").child(
            text(tr("codescanner.trace_missing"))
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    };
    let mut section = view().w_full().flex_col().gap_1p5();
    if let Some(message) = trace
        .message
        .as_deref()
        .filter(|message| !message.trim().is_empty())
    {
        section = section.child(
            text(SharedString::from(message.to_owned()))
                .test_id("codescanner.trace.message")
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        );
    }
    let total = trace.steps.len();
    let mut steps = view()
        .w_full()
        .flex_col()
        .gap_0p5()
        .test_id("codescanner.trace.steps");
    for (index, step) in trace.steps.iter().enumerate() {
        steps = steps.child(trace_step_row(report, project_root, index, step, total));
    }
    section.child(steps)
}

fn trace_step_row(
    report: &CodeScannerReport,
    project_root: &Path,
    index: usize,
    step: &CodeScannerTraceStep,
    total: usize,
) -> impl IntoElement {
    let anchor = element_ref();
    trace_anchors().with_untracked(|anchors| {
        anchors.0.borrow_mut().insert(index, anchor);
    });
    if take_trace_focus_request(index) {
        crate::projects::after_render(move || anchor.focus());
    }
    let scanner = state();
    let owner = crate::projects::owner();
    let location = trace_location(&report.root, project_root, &step.file);
    let message = if step.message.trim().is_empty() {
        nsh_core::t!("codescanner.trace_step", index = index + 1)
    } else {
        step.message.clone()
    };
    let label = format!(
        "[{file}][{line}, {column}]",
        file = location.display,
        line = step.line,
        column = step.column
    );
    let full = format!("{}:{}:{}", location.file.display(), step.line, step.column);
    let accessibility = format!("{message} {label}");
    let display_label = location.display.clone();
    let nav_file = location.file;
    let line = step.line;
    let column = step.column;
    let focused = signal(false);
    anchor.on_focus_in(move || {
        focused.set(true);
        escape_focus().update(|e| e.trace = true);
        anchor.reveal(RevealOptions::default().vertical(ScrollAlignment::Nearest));
    });
    anchor.on_focus_out(move || {
        focused.set(false);
        escape_focus().update(|e| e.trace = false);
    });
    effect(move || {
        if !focused.get() {
            return;
        }
        let opts = nsh_core::element::KeyOptions {
            when: nsh_core::keymap::When::Always,
            for_focus: true,
            ..Default::default()
        };
        let up = index.saturating_sub(1);
        let down = (index + 1).min(total.saturating_sub(1));
        let last = total.saturating_sub(1);
        for (key, target, repeat) in [
            ("up", up, true),
            ("down", down, true),
            ("home", 0, false),
            ("end", last, false),
        ] {
            nsh_core::element::on_key_with(
                key,
                nsh_core::element::KeyOptions { repeat, ..opts },
                move |_| focus_trace_step(target),
            );
        }
        nsh_core::element::on_key_with("escape", opts, move |_| focus_selected_finding());
        nsh_core::element::on_key_with("left", opts, move |_| focus_selected_finding());
    });
    button()
        .element_ref(&anchor)
        .test_id(&format!("codescanner.trace.step.{index}"))
        .accessibility_label(SharedString::from(accessibility))
        .focusable(true)
        .focus_visible(|style| style.outline(px(2.)).outline_color(|| theme().ring))
        .on_press_down(move || anchor.focus())
        .on_press(move || {
            if !open_trace_location(
                scanner,
                owner,
                nav_file.clone(),
                line,
                column,
                display_label.clone(),
            ) {
                crate::projects::after_render(move || focus_trace_step(index));
            }
        })
        .w_full()
        .min_w(px(0.))
        .px_2()
        .py_1()
        .flex_row()
        .items_center()
        .gap_1p5()
        .rounded(px(4.))
        .hover(|style| style.bg(|| theme().accent))
        .tooltip(hint_tooltip(SharedString::from(full)))
        .child(
            view()
                .w(px(6.))
                .h(px(6.))
                .flex_shrink_0()
                .rounded_full()
                .bg(|| theme().ring),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_col()
                .gap_0p5()
                .child(
                    text(SharedString::from(message))
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    text(SharedString::from(label))
                        .test_id(&format!("codescanner.trace.location.{index}"))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
}

fn empty_detail_pane() -> View {
    clear_trace_anchors();
    view()
        .w_full()
        .h_full()
        .flex_col()
        .child(trace_header(None))
        .child(
            view()
                .w_full()
                .flex_1()
                .px_3()
                .pt(px(36.))
                .flex_col()
                .items_center()
                .gap_2()
                .child(
                    text(tr("codescanner.trace_select_finding"))
                        .test_id("codescanner.trace.empty")
                        .text_size(px(12.5))
                        .text_color(|| theme().muted_foreground),
                )
                .child(
                    text(tr("codescanner.select_finding"))
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground),
                ),
        )
}

fn detail_pane() -> impl IntoElement {
    dynamic(|| {
        let selected = state().with(|s| {
            let index = s.selected?;
            let report = s.report.as_ref()?;
            let finding = report.findings.get(index)?.clone();
            let scenes = effective_scene_filter(report, &s.scene);
            matches_filters(&finding, s.filter, s.severity, scenes.as_ref())
                .then(|| (Arc::clone(report), index, finding))
        });
        let Some((report, index, finding)) = selected else {
            return empty_detail_pane().into_element();
        };
        let project_root = store::current_project_root_untracked();
        let trace = finding.reported_trace();
        let relative = finding
            .file
            .strip_prefix(&report.root)
            .or_else(|_| finding.file.strip_prefix(&project_root))
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| finding.file.display().to_string());
        let location = format!("{relative}:{}:{}", finding.line, finding.column);
        let finding_for_source = finding.clone();
        let mut content = view()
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
            .child(trace_section(&report, &project_root, trace))
            .child(view().w_full().h(px(1.)).bg(|| theme().border))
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
            content = content.child(
                text(SharedString::from(nsh_core::t!(
                    "codescanner.module",
                    name = module
                )))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
            );
        }
        if !finding.snippet.is_empty() {
            content = content.child(
                text(SharedString::from(finding.snippet.clone()))
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
            );
        }
        if let Some(reference) = &finding.reference {
            content = content.child(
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
            content = content.child(
                text(SharedString::from(format!(
                    "{}: {fix_title}",
                    nsh_core::t!("codescanner.fix")
                )))
                .text_size(px(11.5))
                .text_color(|| theme().muted_foreground),
            );
        }
        content = content.child(actions);
        view()
            .w_full()
            .h_full()
            .flex_col()
            .child(trace_header(trace.map(|trace| trace.steps.len())))
            .child(content)
            .into_element()
    })
}

pub(crate) fn panel() -> View {
    let probed_key = stored(None::<(open_deveco_core::ToolchainSettings, bool)>);
    effect(move || {
        let toolchain = store::current_toolchain();
        let visible = BottomTab::CodeScanner.visible();
        let key = (toolchain, visible);
        let missing = state().with_untracked(|s| s.availability.is_none());
        if missing || probed_key.with(|prev| prev.as_ref() != Some(&key)) {
            probed_key.replace(Some(key));
            refresh_availability();
        }
    });
    let panel_ref = element_ref();
    let panel_focused = signal(false);
    panel_ref.on_focus_in(move || panel_focused.set(true));
    panel_ref.on_focus_out(move || panel_focused.set(false));
    effect(move || {
        if !panel_focused.get() || crate::modals::is_open() {
            return;
        }
        let inner_escape_owner = state().with(|s| {
            s.config_open
                || s.scene_open
                || s.sort_open
                || (escape_focus().with(|e| e.filters) && s.severity.is_some())
        }) || escape_focus().with(|e| e.trace);
        if !inner_escape_owner {
            crate::modals::dismiss_on_escape(focus_editor);
        }
    });
    view()
        .element_ref(&panel_ref)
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
                        .w(px(320.))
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
        CodeScannerFinding, CodeScannerFix, CodeScannerTrace, CodeScannerTraceStep, CoreError,
        CoreResult, Diagnostic, LanguageId, LspService,
    };
    use std::path::{Path, PathBuf};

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
                    execution_trace: None,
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
                    execution_trace: None,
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

    fn report_entries(entries: &[(&str, CodeScannerCategory, CodeScanRisk)]) -> CodeScannerReport {
        CodeScannerReport {
            root: PathBuf::new(),
            engine: "mock".into(),
            scanned_files: entries.len().max(1),
            duration_ms: 3,
            config: CodeScannerConfig::default(),
            findings: entries
                .iter()
                .enumerate()
                .map(|(index, (rule, category, risk))| CodeScannerFinding {
                    rule: (*rule).into(),
                    category: *category,
                    risk: *risk,
                    title: format!("Finding {index}"),
                    message: format!("Message {index}"),
                    file: PathBuf::from("/tmp/Index.ets"),
                    line: index + 1,
                    column: 1,
                    end_line: index + 1,
                    end_column: 2,
                    module: Some("entry".into()),
                    snippet: String::new(),
                    fix: None,
                    reference: None,
                    execution_trace: None,
                })
                .collect(),
            warnings: Vec::new(),
        }
    }

    fn mixed_report() -> CodeScannerReport {
        report_entries(&[
            (
                "security/plaintext-http",
                CodeScannerCategory::Security,
                CodeScanRisk::High,
            ),
            (
                "privacy/clipboard-access",
                CodeScannerCategory::PrivacyCompliance,
                CodeScanRisk::Medium,
            ),
            (
                "api/deprecated-api",
                CodeScannerCategory::ApiCompliance,
                CodeScanRisk::Low,
            ),
        ])
    }

    fn privacy_api_report() -> CodeScannerReport {
        report_entries(&[
            (
                "privacy/clipboard-access",
                CodeScannerCategory::PrivacyCompliance,
                CodeScanRisk::Medium,
            ),
            (
                "api/deprecated-api",
                CodeScannerCategory::ApiCompliance,
                CodeScanRisk::Low,
            ),
        ])
    }

    #[test]
    fn scenes_track_report_rule_groups_and_prune_stale_entries() {
        let report = mixed_report();
        assert_eq!(
            report_scenes(&report).into_iter().collect::<Vec<_>>(),
            vec!["api", "privacy", "security"]
        );
        assert!(report_scenes(&report_entries(&[])).is_empty());

        let mut state = State {
            report: Some(Arc::new(mixed_report())),
            scene: Some(
                ["security".to_owned(), "privacy".to_owned()]
                    .into_iter()
                    .collect(),
            ),
            ..Default::default()
        };
        normalize_scene_selection(&mut state);
        assert_eq!(
            state.scene,
            Some(
                ["security".to_owned(), "privacy".to_owned()]
                    .into_iter()
                    .collect()
            )
        );
        // The stale security scene is dropped while privacy stays selected.
        state.report = Some(Arc::new(privacy_api_report()));
        normalize_scene_selection(&mut state);
        assert_eq!(
            state.scene,
            Some(["privacy".to_owned()].into_iter().collect())
        );

        // When all chosen scenes vanish, the new report falls back to all scenes.
        state.scene = Some(["security".to_owned()].into_iter().collect());
        normalize_scene_selection(&mut state);
        assert_eq!(state.scene, None);

        // Selecting every scene of the current report clears the explicit filter.
        state.report = Some(Arc::new(report));
        state.scene = Some(
            ["security".to_owned(), "privacy".to_owned()]
                .into_iter()
                .collect(),
        );
        normalize_scene_selection(&mut state);
        assert_eq!(
            state.scene,
            Some(
                ["security".to_owned(), "privacy".to_owned()]
                    .into_iter()
                    .collect()
            )
        );
        let two_scenes = report_entries(&[
            (
                "security/plaintext-http",
                CodeScannerCategory::Security,
                CodeScanRisk::High,
            ),
            (
                "privacy/clipboard-access",
                CodeScannerCategory::PrivacyCompliance,
                CodeScanRisk::Medium,
            ),
        ]);
        state.report = Some(Arc::new(two_scenes));
        normalize_scene_selection(&mut state);
        assert_eq!(state.scene, None);

        // An explicit empty selection stays empty rather than selecting everything.
        state.scene = Some(BTreeSet::new());
        normalize_scene_selection(&mut state);
        assert_eq!(state.scene, Some(BTreeSet::new()));
    }

    #[test]
    fn scene_filter_combines_with_category_and_severity() {
        let report = report_entries(&[
            (
                "security/plaintext-http",
                CodeScannerCategory::Security,
                CodeScanRisk::High,
            ),
            (
                "privacy/clipboard-access",
                CodeScannerCategory::PrivacyCompliance,
                CodeScanRisk::Medium,
            ),
        ]);
        let security = report.findings[0].clone();
        let privacy = report.findings[1].clone();
        let only_security: BTreeSet<String> = ["security".to_owned()].into();
        assert!(matches_filters(
            &security,
            Some(CodeScannerCategory::Security),
            Some(CodeScannerSeverity::Error),
            Some(&only_security)
        ));
        assert!(!matches_filters(
            &security,
            Some(CodeScannerCategory::PrivacyCompliance),
            Some(CodeScannerSeverity::Error),
            Some(&only_security)
        ));
        assert!(!matches_filters(
            &security,
            Some(CodeScannerCategory::Security),
            Some(CodeScannerSeverity::Warn),
            Some(&only_security)
        ));
        assert!(!matches_filters(
            &privacy,
            Some(CodeScannerCategory::PrivacyCompliance),
            Some(CodeScannerSeverity::Warn),
            Some(&only_security)
        ));
        let none: BTreeSet<String> = BTreeSet::new();
        assert!(!matches_filters(&privacy, None, None, Some(&none)));
        assert!(matches_filters(&privacy, None, None, None));
    }

    #[component]
    fn SceneResultsHarness() -> impl IntoElement {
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
            .child(scene_filter())
            .child(results_body())
    }

    fn checked(app: &Headless, id: &str) -> Result<Option<nsh_core::Checked>, String> {
        Ok(app.screen().accessibility_state(id)?.checked)
    }

    #[test]
    fn scene_filter_generates_options_and_handles_select_all_and_clear() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SceneResultsHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(900.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.scene")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.finding.1")?;
        assert_eq!(app.screen().count("id:codescanner.scene.privacy")?, 0);

        app.press("id:codescanner.scene")?;
        app.wait_for("id:codescanner.scene.all")?;
        app.wait_for("id:codescanner.scene.security")?;
        app.wait_for("id:codescanner.scene.privacy")?;
        assert_eq!(app.screen().count("id:codescanner.scene.api")?, 0);
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::True)
        );
        assert_eq!(
            checked(&app, "id:codescanner.scene.security")?,
            Some(nsh_core::Checked::True)
        );
        assert_eq!(
            checked(&app, "id:codescanner.scene.privacy")?,
            Some(nsh_core::Checked::True)
        );

        // A partial selection shows the mixed state and hides the other scene.
        app.press("id:codescanner.scene.privacy")?;
        app.wait_for_gone(
            "id:codescanner.finding.1",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:codescanner.finding.0")?;
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::Mixed)
        );
        app.wait_for("1 of 2 scenes")?;

        // Removing the last selected scene yields an empty result, not all scenes.
        app.press("id:codescanner.scene.security")?;
        app.wait_for("No findings match the current filters.")?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::False)
        );
        app.wait_for("No scenes selected")?;

        // Select all from none, then unselect all by pressing it again.
        app.press("id:codescanner.scene.all")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.finding.1")?;
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::True)
        );
        app.press("id:codescanner.scene.all")?;
        app.wait_for("No findings match the current filters.")?;
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::False)
        );

        // Delete one scene to leave a partial selection, then Clear restores all.
        app.press("id:codescanner.scene.all")?;
        app.wait_for("id:codescanner.finding.1")?;
        app.press("id:codescanner.scene.privacy")?;
        app.wait_for_gone(
            "id:codescanner.finding.1",
            std::time::Duration::from_secs(1),
        )?;
        app.press("id:codescanner.scene.clear")?;
        app.wait_for("id:codescanner.finding.1")?;
        app.wait_for("id:codescanner.finding.0")?;
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::True)
        );
        Ok(())
    }

    #[test]
    fn scene_filter_works_with_severity_and_category_filters() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SeverityResultsHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(1000.), px(620.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.scene")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.finding.1")?;

        app.press("id:codescanner.scene")?;
        app.wait_for("id:codescanner.scene.security")?;
        // Keep privacy only.
        app.press("id:codescanner.scene.security")?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:codescanner.finding.1")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.scene.security",
            std::time::Duration::from_secs(1),
        )?;

        // Category Security intersects the privacy scene to an empty result.
        app.press("id:codescanner.filter.security")?;
        app.wait_for("No findings match the current filters.")?;
        app.press("id:codescanner.filter.all")?;
        app.wait_for("id:codescanner.finding.1")?;

        // Severity Error intersects the privacy scene to an empty result; Warn restores it.
        app.press("id:codescanner.severity.error")?;
        app.wait_for("No findings match the current filters.")?;
        app.press("id:codescanner.severity.warn")?;
        app.wait_for("id:codescanner.finding.1")?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;
        Ok(())
    }

    #[component]
    fn SceneSwitchHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::seed_project_root(PathBuf::from("/tmp/open-deveco-codescanner"));
        state().set(State {
            report: Some(Arc::new(mixed_report())),
            scene: Some(
                ["security".to_owned(), "privacy".to_owned()]
                    .into_iter()
                    .collect(),
            ),
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(
                row()
                    .gap_2()
                    .child(
                        button()
                            .test_id("test.switch")
                            .on_press(|| {
                                state().update(|s| install_report(s, privacy_api_report()));
                            })
                            .child(text("Switch report")),
                    )
                    .child(
                        button()
                            .test_id("test.empty")
                            .on_press(|| {
                                state().update(|s| install_report(s, report_entries(&[])));
                            })
                            .child(text("Empty report")),
                    ),
            )
            .child(scene_filter())
            .child(results_body())
    }

    #[test]
    fn scene_filter_drops_stale_scenes_and_never_invents_empty_scenes() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SceneSwitchHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(1000.), px(620.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.scene")?;
        app.wait_for("2 of 3 scenes")?;
        app.press("id:codescanner.scene")?;
        app.wait_for("id:codescanner.scene.api")?;
        app.wait_for("id:codescanner.scene.security")?;
        app.wait_for("id:codescanner.scene.privacy")?;
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::Mixed)
        );
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.scene.menu",
            std::time::Duration::from_secs(1),
        )?;

        // privacy survives, stale security is removed, new api stays unselected.
        app.press("id:test.switch")?;
        app.wait_for("1 of 2 scenes")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for_gone(
            "id:codescanner.finding.1",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for_gone(
            "id:codescanner.finding.2",
            std::time::Duration::from_secs(1),
        )?;
        app.press("id:codescanner.scene")?;
        app.wait_for("id:codescanner.scene.menu")?;
        app.wait_for("id:codescanner.scene.privacy")?;
        app.wait_for("id:codescanner.scene.api")?;
        app.wait_for_gone(
            "id:codescanner.scene.security",
            std::time::Duration::from_secs(1),
        )?;
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::Mixed)
        );
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.scene.menu",
            std::time::Duration::from_secs(1),
        )?;
        app.press("id:test.empty")?;
        app.wait_for("No scenes")?;
        app.wait_for("No findings match the current filters.")?;
        app.press("id:codescanner.scene")?;
        app.wait_for("No scenes in this report.")?;
        assert_eq!(app.screen().count("id:codescanner.scene.all")?, 0);
        assert_eq!(app.screen().count("id:codescanner.scene.privacy")?, 0);
        assert_eq!(app.screen().count("id:codescanner.scene.security")?, 0);
        assert_eq!(app.screen().count("id:codescanner.scene.api")?, 0);
        Ok(())
    }

    #[test]
    fn scene_filter_keyboard_opens_toggles_and_returns_focus() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SceneResultsHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(900.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.scene")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.finding.1")?;
        app.type_text("id:codescanner.before", "x")?;

        // Tab reaches the trigger; Return opens the dropdown and focuses Select all.
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:codescanner.scene.all")?;
        app.press_key("return")?;
        app.wait_for("No findings match the current filters.")?;
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::False)
        );

        // Escape closes the popup and returns focus to the trigger.
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.scene.all",
            std::time::Duration::from_secs(1),
        )?;
        app.press_key("return")?;
        app.wait_for("id:codescanner.scene.all")?;

        // Tab moves to the first scene; Space toggles it and updates the mixed state.
        app.press_key("tab")?;
        app.press_key("space")?;
        app.wait_for("id:codescanner.finding.1")?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::Mixed)
        );

        // Return toggles the next scene too, selecting both scenes again.
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.finding.1")?;
        assert_eq!(
            checked(&app, "id:codescanner.scene.all")?,
            Some(nsh_core::Checked::True)
        );
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.scene.all",
            std::time::Duration::from_secs(1),
        )?;

        // Down arrow opens the focused trigger from the keyboard as well.
        app.press_key("down")?;
        app.wait_for("id:codescanner.scene.all")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.scene.all",
            std::time::Duration::from_secs(1),
        )
    }

    fn sortable_finding(
        index: usize,
        rule: &str,
        category: CodeScannerCategory,
        risk: CodeScanRisk,
        file: &str,
        line: usize,
        column: usize,
    ) -> CodeScannerFinding {
        CodeScannerFinding {
            rule: rule.into(),
            category,
            risk,
            title: format!("Finding {index}"),
            message: format!("Message {index}"),
            file: PathBuf::from(file),
            line,
            column,
            end_line: line,
            end_column: column + 1,
            module: Some("entry".into()),
            snippet: String::new(),
            fix: None,
            reference: None,
            execution_trace: None,
        }
    }

    fn sortable_report() -> CodeScannerReport {
        CodeScannerReport {
            root: PathBuf::new(),
            engine: "mock".into(),
            scanned_files: 2,
            duration_ms: 4,
            config: CodeScannerConfig::default(),
            findings: vec![
                sortable_finding(
                    0,
                    "security/z-rule",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "/tmp/b.ets",
                    5,
                    1,
                ),
                sortable_finding(
                    1,
                    "security/a-rule",
                    CodeScannerCategory::Security,
                    CodeScanRisk::Low,
                    "/tmp/a.ets",
                    9,
                    1,
                ),
                sortable_finding(
                    2,
                    "security/a-rule",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "/tmp/a.ets",
                    2,
                    1,
                ),
                sortable_finding(
                    3,
                    "api/x-rule",
                    CodeScannerCategory::ApiCompliance,
                    CodeScanRisk::Medium,
                    "/tmp/a.ets",
                    2,
                    1,
                ),
                sortable_finding(
                    4,
                    "security/a-rule",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "/tmp/a.ets",
                    1,
                    1,
                ),
            ],
            warnings: Vec::new(),
        }
    }

    fn sorted_order(
        report: &CodeScannerReport,
        field: ScannerSortField,
        direction: SortDirection,
    ) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..report.findings.len()).collect();
        sort_indices(report, &mut indices, field, direction);
        indices
    }

    #[test]
    fn sorting_orders_findings_with_stable_tie_breakers_and_filters() {
        let report = sortable_report();
        assert_eq!(
            sorted_order(
                &report,
                ScannerSortField::Severity,
                SortDirection::Descending
            ),
            vec![4, 2, 0, 3, 1]
        );
        assert_eq!(
            sorted_order(
                &report,
                ScannerSortField::Severity,
                SortDirection::Ascending
            ),
            vec![1, 3, 4, 2, 0]
        );
        assert_eq!(
            sorted_order(&report, ScannerSortField::File, SortDirection::Ascending),
            vec![4, 2, 3, 1, 0]
        );
        assert_eq!(
            sorted_order(&report, ScannerSortField::File, SortDirection::Descending),
            vec![0, 4, 2, 3, 1]
        );
        assert_eq!(
            sorted_order(&report, ScannerSortField::Rule, SortDirection::Ascending),
            vec![3, 4, 2, 1, 0]
        );
        assert_eq!(
            sorted_order(&report, ScannerSortField::Rule, SortDirection::Descending),
            vec![0, 4, 2, 1, 3]
        );

        // The direction only reverses the primary key; equal keys keep their
        // deterministic file/position/rule/original-index tie-breakers.
        let duplicate = CodeScannerReport {
            findings: vec![
                sortable_finding(
                    0,
                    "security/a-rule",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "/tmp/a.ets",
                    1,
                    1,
                ),
                sortable_finding(
                    1,
                    "security/a-rule",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "/tmp/a.ets",
                    1,
                    1,
                ),
            ],
            ..sortable_report()
        };
        for field in ScannerSortField::ALL {
            for direction in [SortDirection::Ascending, SortDirection::Descending] {
                assert_eq!(sorted_order(&duplicate, field, direction), vec![0, 1]);
            }
        }

        let security_scene: BTreeSet<String> = ["security".to_owned()].into();
        assert_eq!(
            sorted_visible_indices(
                &report,
                Some(CodeScannerCategory::Security),
                Some(CodeScannerSeverity::Error),
                Some(&security_scene),
                ScannerSortField::File,
                SortDirection::Descending,
            ),
            vec![0, 4, 2]
        );
        assert_eq!(
            sorted_visible_indices(
                &report,
                Some(CodeScannerCategory::Security),
                Some(CodeScannerSeverity::Error),
                Some(&security_scene),
                ScannerSortField::File,
                SortDirection::Ascending,
            ),
            vec![4, 2, 0]
        );
        assert_eq!(
            sorted_visible_indices(
                &report,
                Some(CodeScannerCategory::Security),
                None,
                None,
                ScannerSortField::Rule,
                SortDirection::Ascending,
            ),
            vec![4, 2, 1, 0]
        );
        assert_eq!(
            sorted_visible_indices(
                &report,
                None,
                None,
                Some(&security_scene),
                ScannerSortField::Rule,
                SortDirection::Ascending,
            ),
            vec![4, 2, 1, 0]
        );
        assert_eq!(
            risk_group_order(SortDirection::Descending),
            CodeScanRisk::ALL.to_vec()
        );
        assert_eq!(
            risk_group_order(SortDirection::Ascending),
            CodeScanRisk::ALL.iter().copied().rev().collect::<Vec<_>>()
        );
    }

    #[component]
    fn SortResultsHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::seed_project_root(PathBuf::from("/tmp/open-deveco-codescanner"));
        state().set(State {
            report: Some(Arc::new(sortable_report())),
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(text_field().auto_focus(true).test_id("codescanner.before"))
            .child(filters())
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
                            .child(results_body()),
                    )
                    .child(
                        view()
                            .w(px(280.))
                            .flex_shrink_0()
                            .h_full()
                            .child(scroll().size_full().child(detail_pane())),
                    ),
            )
    }

    fn finding_order(screen: &nsh_testing::Screen, expected: &[usize]) -> bool {
        let mut previous = f32::NEG_INFINITY;
        for index in expected {
            let selector = format!("id:codescanner.finding.{index}");
            let Ok(Some(layout)) = screen.layout(&selector) else {
                return false;
            };
            let y = layout.bounds.origin.y.0;
            if y <= previous {
                return false;
            }
            previous = y;
        }
        true
    }

    fn wait_finding_order(app: &mut Headless, expected: &[usize]) -> Result<(), String> {
        let what = format!("finding order {expected:?}");
        app.wait_until(&what, std::time::Duration::from_secs(1), |screen| {
            finding_order(screen, expected)
        })
    }

    fn wait_control_label(
        app: &mut Headless,
        selector: &str,
        expected: &str,
    ) -> Result<(), String> {
        let expected = expected.to_owned();
        let what = format!("{selector} label {expected}");
        app.wait_until(&what, std::time::Duration::from_secs(1), |screen| {
            screen
                .accessibility(Some(selector))
                .ok()
                .flatten()
                .and_then(|node| node.label)
                .as_deref()
                == Some(expected.as_str())
        })
    }

    #[test]
    fn sort_controls_reorder_results_and_keep_selection_detail_and_filters() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SortResultsHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(1100.), px(720.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.sort")?;
        app.wait_for("id:codescanner.sort.direction")?;
        app.wait_for("id:codescanner.risk.high")?;
        app.wait_for("id:codescanner.risk.medium")?;
        app.wait_for("id:codescanner.risk.low")?;
        wait_finding_order(&mut app, &[4, 2, 0, 3, 1])?;
        wait_control_label(&mut app, "id:codescanner.sort", "Sort: Severity")?;
        wait_control_label(&mut app, "id:codescanner.sort.direction", "Descending")?;

        app.press("id:codescanner.finding.2")?;
        app.wait_for("id:codescanner.details")?;
        app.wait_for("Message 2")?;
        assert!(app.screen().selected("id:codescanner.finding.2")?);

        // Keep a filter active while reordering: the detail pane and selected
        // finding must stay with the original finding.
        app.press("id:codescanner.filter.security")?;
        app.wait_for_gone(
            "id:codescanner.finding.3",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("Message 2")?;
        assert!(app.screen().selected("id:codescanner.filter.security")?);
        assert!(app.screen().selected("id:codescanner.finding.2")?);

        // Choosing Rule from the menu switches the flat order and closes the menu.
        app.press("id:codescanner.sort")?;
        app.wait_for("id:codescanner.sort.menu")?;
        app.wait_for("id:codescanner.sort.severity")?;
        app.wait_for("id:codescanner.sort.file")?;
        app.wait_for("id:codescanner.sort.rule")?;
        assert!(app.screen().selected("id:codescanner.sort.severity")?);
        app.press("id:codescanner.sort.rule")?;
        app.wait_for_gone(
            "id:codescanner.sort.menu",
            std::time::Duration::from_secs(1),
        )?;
        wait_control_label(&mut app, "id:codescanner.sort", "Sort: Rule")?;
        wait_finding_order(&mut app, &[0, 4, 2, 1])?;
        app.wait_for("Message 2")?;
        assert!(app.screen().selected("id:codescanner.filter.security")?);
        assert!(app.screen().selected("id:codescanner.finding.2")?);

        // Direction toggles in place without touching filters or selection.
        app.press("id:codescanner.sort.direction")?;
        wait_control_label(&mut app, "id:codescanner.sort.direction", "Ascending")?;
        wait_finding_order(&mut app, &[4, 2, 1, 0])?;
        app.wait_for("Message 2")?;
        assert!(app.screen().selected("id:codescanner.filter.security")?);
        assert!(app.screen().selected("id:codescanner.finding.2")?);

        app.press("id:codescanner.sort.direction")?;
        wait_control_label(&mut app, "id:codescanner.sort.direction", "Descending")?;
        wait_finding_order(&mut app, &[0, 4, 2, 1])?;
        app.wait_for("Message 2")?;

        // File sorting uses each file's name, then position; switching back to
        // Severity restores the risk groups, now in ascending order.
        app.press("id:codescanner.sort")?;
        app.wait_for("id:codescanner.sort.file")?;
        app.press("id:codescanner.sort.file")?;
        app.wait_for_gone(
            "id:codescanner.sort.menu",
            std::time::Duration::from_secs(1),
        )?;
        wait_control_label(&mut app, "id:codescanner.sort", "Sort: File")?;
        wait_finding_order(&mut app, &[0, 4, 2, 1])?;
        app.press("id:codescanner.sort.direction")?;
        wait_control_label(&mut app, "id:codescanner.sort.direction", "Ascending")?;
        wait_finding_order(&mut app, &[4, 2, 1, 0])?;

        app.press("id:codescanner.sort")?;
        app.wait_for("id:codescanner.sort.severity")?;
        app.press("id:codescanner.sort.severity")?;
        app.wait_for_gone(
            "id:codescanner.sort.menu",
            std::time::Duration::from_secs(1),
        )?;
        wait_finding_order(&mut app, &[1, 4, 2, 0])?;
        app.wait_for("id:codescanner.risk.low")?;
        app.wait_for("id:codescanner.risk.high")?;
        app.wait_for("Message 2")?;
        assert!(app.screen().selected("id:codescanner.filter.security")?);
        assert!(app.screen().selected("id:codescanner.finding.2")?);
        Ok(())
    }

    #[component]
    fn SortKeyboardHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::seed_project_root(PathBuf::from("/tmp/open-deveco-codescanner"));
        state().set(State {
            report: Some(Arc::new(sortable_report())),
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(text_field().auto_focus(true).test_id("codescanner.before"))
            .child(sort_bar())
            .child(results_body())
    }

    #[test]
    fn sort_controls_support_keyboard_open_select_cancel_and_focus_return() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SortKeyboardHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(900.), px(520.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.sort")?;
        app.wait_for("id:codescanner.sort.direction")?;
        wait_finding_order(&mut app, &[4, 2, 0, 3, 1])?;
        wait_control_label(&mut app, "id:codescanner.sort", "Sort: Severity")?;
        wait_control_label(&mut app, "id:codescanner.sort.direction", "Descending")?;
        app.type_text("id:codescanner.before", "x")?;

        // Tab reaches the sort trigger; Return opens the menu on Severity.
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:codescanner.sort.menu")?;
        app.wait_for("id:codescanner.sort.file")?;
        app.press_key("down")?;
        app.press_key("return")?;
        app.wait_for_gone(
            "id:codescanner.sort.menu",
            std::time::Duration::from_secs(1),
        )?;
        wait_control_label(&mut app, "id:codescanner.sort", "Sort: File")?;
        wait_finding_order(&mut app, &[0, 4, 2, 3, 1])?;

        // Opening again focuses the selected File option; Up/Escape cancels
        // the change and returns focus to the trigger.
        app.press_key("return")?;
        app.wait_for("id:codescanner.sort.menu")?;
        app.press_key("up")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.sort.menu",
            std::time::Duration::from_secs(1),
        )?;
        wait_control_label(&mut app, "id:codescanner.sort", "Sort: File")?;
        wait_finding_order(&mut app, &[0, 4, 2, 3, 1])?;

        // Focus returned to the trigger, so Tab advances to the direction
        // toggle and Return flips the direction in place.
        app.press_key("tab")?;
        app.press_key("return")?;
        wait_control_label(&mut app, "id:codescanner.sort.direction", "Ascending")?;
        wait_finding_order(&mut app, &[4, 2, 3, 1, 0])?;

        // Shift+Tab goes back to the trigger; Down opens the popup as well.
        app.press_key("shift+tab")?;
        app.press_key("down")?;
        app.wait_for("id:codescanner.sort.menu")?;
        app.wait_for("id:codescanner.sort.rule")?;
        app.press_key("down")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.sort.menu",
            std::time::Duration::from_secs(1),
        )?;
        wait_control_label(&mut app, "id:codescanner.sort", "Sort: File")?;
        wait_finding_order(&mut app, &[4, 2, 3, 1, 0])?;

        // Escape returned focus to the trigger once more.
        app.press_key("return")?;
        app.wait_for("id:codescanner.sort.menu")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.sort.menu",
            std::time::Duration::from_secs(1),
        )
    }

    #[test]
    fn rule_groups_order_by_direction_and_keep_sorted_children() {
        let report = sortable_report();
        let desc = sorted_visible_indices(
            &report,
            None,
            None,
            None,
            ScannerSortField::Severity,
            SortDirection::Descending,
        );
        let groups = rule_groups(&report, &desc, SortDirection::Descending);
        assert_eq!(
            groups
                .iter()
                .map(|(rule, _)| rule.as_str())
                .collect::<Vec<_>>(),
            vec!["security/z-rule", "security/a-rule", "api/x-rule"]
        );
        assert_eq!(groups[0].1, vec![0]);
        assert_eq!(groups[1].1, vec![4, 2, 1]);
        assert_eq!(groups[2].1, vec![3]);

        let asc = sorted_visible_indices(
            &report,
            None,
            None,
            None,
            ScannerSortField::Severity,
            SortDirection::Ascending,
        );
        let groups = rule_groups(&report, &asc, SortDirection::Ascending);
        assert_eq!(
            groups
                .iter()
                .map(|(rule, _)| rule.as_str())
                .collect::<Vec<_>>(),
            vec!["api/x-rule", "security/a-rule", "security/z-rule"]
        );
        assert_eq!(groups[0].1, vec![3]);
        assert_eq!(groups[1].1, vec![1, 4, 2]);
        assert_eq!(groups[2].1, vec![0]);

        // File and Rule sorting change the order inside each group; the
        // group order itself follows the rule ID in the sort direction.
        let by_file = sorted_visible_indices(
            &report,
            None,
            None,
            None,
            ScannerSortField::File,
            SortDirection::Ascending,
        );
        let groups = rule_groups(&report, &by_file, SortDirection::Ascending);
        assert_eq!(
            groups
                .iter()
                .map(|(rule, _)| rule.as_str())
                .collect::<Vec<_>>(),
            vec!["api/x-rule", "security/a-rule", "security/z-rule"]
        );
        assert_eq!(groups[1].1, vec![4, 2, 1]);

        let by_rule = sorted_visible_indices(
            &report,
            None,
            None,
            None,
            ScannerSortField::Rule,
            SortDirection::Descending,
        );
        let groups = rule_groups(&report, &by_rule, SortDirection::Descending);
        assert_eq!(groups[0].1, vec![0]);
        assert_eq!(groups[1].1, vec![4, 2, 1]);
        assert_eq!(groups[2].1, vec![3]);

        // Filters narrow both the groups and their counts.
        let security_scene: BTreeSet<String> = ["security".to_owned()].into();
        let filtered = sorted_visible_indices(
            &report,
            Some(CodeScannerCategory::Security),
            Some(CodeScannerSeverity::Error),
            Some(&security_scene),
            ScannerSortField::File,
            SortDirection::Descending,
        );
        let groups = rule_groups(&report, &filtered, SortDirection::Descending);
        assert_eq!(
            groups
                .iter()
                .map(|(rule, _)| rule.as_str())
                .collect::<Vec<_>>(),
            vec!["security/z-rule", "security/a-rule"]
        );
        assert_eq!(groups[0].1, vec![0]);
        assert_eq!(groups[1].1, vec![4, 2]);

        assert_eq!(highest_group_risk(&report, &[4, 1]), CodeScanRisk::High);
        assert_eq!(highest_group_risk(&report, &[3]), CodeScanRisk::Medium);
        assert_eq!(highest_group_risk(&report, &[1]), CodeScanRisk::Low);
    }

    #[test]
    fn collapsed_rules_prune_stale_report_entries_and_keep_selection() {
        let mut state = State {
            report: Some(Arc::new(mixed_report())),
            by_rule: true,
            collapsed_rules: [
                "security/plaintext-http".to_owned(),
                "privacy/clipboard-access".to_owned(),
                "api/removed".to_owned(),
            ]
            .into_iter()
            .collect(),
            selected: Some(1),
            ..Default::default()
        };
        normalize_collapsed_rules(&mut state);
        assert_eq!(
            state.collapsed_rules,
            [
                "privacy/clipboard-access".to_owned(),
                "security/plaintext-http".to_owned()
            ]
            .into_iter()
            .collect()
        );
        assert_eq!(state.selected, Some(1));
        clear_hidden_selection(&mut state);
        assert_eq!(state.selected, Some(1));

        toggle_collapsed_rule(&mut state, "privacy/clipboard-access");
        assert!(!state.collapsed_rules.contains("privacy/clipboard-access"));
        toggle_collapsed_rule(&mut state, "privacy/clipboard-access");
        assert!(state.collapsed_rules.contains("privacy/clipboard-access"));

        // A new report keeps collapse state for surviving rules, drops stale
        // rules and clears the previous selection.
        install_report(&mut state, privacy_api_report());
        assert_eq!(
            state.collapsed_rules,
            ["privacy/clipboard-access".to_owned()]
                .into_iter()
                .collect()
        );
        assert!(state.by_rule);
        assert_eq!(state.selected, None);

        // Filters still clear a selection hidden by the active filter while
        // grouping remains enabled.
        state.selected = Some(0);
        state.severity = Some(CodeScannerSeverity::Warn);
        clear_hidden_selection(&mut state);
        assert_eq!(state.selected, Some(0));
        state.filter = Some(CodeScannerCategory::Security);
        clear_hidden_selection(&mut state);
        assert_eq!(state.selected, None);

        state
            .collapsed_rules
            .insert("privacy/clipboard-access".to_owned());
        state.report = Some(Arc::new(report_entries(&[])));
        normalize_collapsed_rules(&mut state);
        assert!(state.collapsed_rules.is_empty());
    }

    #[test]
    fn by_rule_groups_filtered_findings_and_preserves_filters_selection_and_details()
    -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SortResultsHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(1100.), px(760.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.by_rule")?;
        app.wait_for("id:codescanner.risk.high")?;
        assert_eq!(
            checked(&app, "id:codescanner.by_rule")?,
            Some(nsh_core::Checked::False)
        );
        assert_eq!(
            app.screen().count("id:codescanner.rule.security/a-rule")?,
            0
        );

        // Narrow to the security scene, Security category and Error severity.
        app.press("id:codescanner.scene")?;
        app.wait_for("id:codescanner.scene.api")?;
        app.press("id:codescanner.scene.api")?;
        app.wait_for("1 of 2 scenes")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.scene.menu",
            std::time::Duration::from_secs(1),
        )?;
        app.press("id:codescanner.filter.security")?;
        app.press("id:codescanner.severity.error")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.finding.2")?;
        app.wait_for("id:codescanner.finding.4")?;
        app.wait_for_gone(
            "id:codescanner.finding.1",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for_gone(
            "id:codescanner.finding.3",
            std::time::Duration::from_secs(1),
        )?;
        app.press("id:codescanner.finding.2")?;
        app.wait_for("id:codescanner.details")?;
        app.wait_for("Message 2")?;
        assert!(app.screen().selected("id:codescanner.finding.2")?);

        // Enabling By Rule groups the filtered findings without changing
        // filters, sort, selection or details.
        app.press("id:codescanner.by_rule")?;
        app.wait_for("id:codescanner.rule.security/z-rule")?;
        app.wait_for("id:codescanner.rule.security/a-rule")?;
        assert_eq!(
            checked(&app, "id:codescanner.by_rule")?,
            Some(nsh_core::Checked::True)
        );
        assert_eq!(app.screen().count("id:codescanner.risk.high")?, 0);
        wait_control_label(
            &mut app,
            "id:codescanner.rule.security/z-rule",
            "security/z-rule · Error (1)",
        )?;
        wait_control_label(
            &mut app,
            "id:codescanner.rule.security/a-rule",
            "security/a-rule · Error (2)",
        )?;
        wait_finding_order(&mut app, &[0, 4, 2])?;
        assert!(app.screen().selected("id:codescanner.filter.security")?);
        assert!(app.screen().selected("id:codescanner.severity.error")?);
        app.wait_for("1 of 2 scenes")?;
        assert!(app.screen().selected("id:codescanner.finding.2")?);
        app.wait_for("Message 2")?;

        // Collapsing a rule hides its rows but keeps the selected finding's
        // detail visible until the group expands again.
        app.press("id:codescanner.rule.security/a-rule")?;
        app.wait_for_gone(
            "id:codescanner.finding.2",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for_gone(
            "id:codescanner.finding.4",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("Message 2")?;
        app.press("id:codescanner.rule.security/a-rule")?;
        app.wait_for("id:codescanner.finding.2")?;
        app.wait_for("id:codescanner.finding.4")?;
        assert!(app.screen().selected("id:codescanner.finding.2")?);
        app.wait_for("Message 2")?;
        wait_finding_order(&mut app, &[0, 4, 2])?;

        // An empty intersection clears the selection and hides every group
        // while By Rule and the other filters stay active.
        app.press("id:codescanner.severity.fatal")?;
        app.wait_for("No findings match the current filters.")?;
        app.wait_for_gone("id:codescanner.details", std::time::Duration::from_secs(1))?;
        assert_eq!(
            checked(&app, "id:codescanner.by_rule")?,
            Some(nsh_core::Checked::True)
        );
        assert_eq!(
            app.screen().count("id:codescanner.rule.security/z-rule")?,
            0
        );
        app.press("id:codescanner.severity.error")?;
        app.wait_for("id:codescanner.rule.security/z-rule")?;
        app.wait_for("id:codescanner.rule.security/a-rule")?;
        app.wait_for("Select a finding to inspect its details.")?;

        // Turning grouping off restores risk groups and keeps every filter.
        app.press("id:codescanner.by_rule")?;
        assert_eq!(
            checked(&app, "id:codescanner.by_rule")?,
            Some(nsh_core::Checked::False)
        );
        app.wait_for_gone(
            "id:codescanner.rule.security/a-rule",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:codescanner.risk.high")?;
        wait_finding_order(&mut app, &[4, 2, 0])?;
        assert!(app.screen().selected("id:codescanner.filter.security")?);
        assert!(app.screen().selected("id:codescanner.severity.error")?);
        app.wait_for("1 of 2 scenes")
    }

    #[test]
    fn by_rule_switch_and_group_headers_support_keyboard_and_escape_focus_return()
    -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<SortKeyboardHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(900.), px(560.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.sort")?;
        app.wait_for("id:codescanner.sort.direction")?;
        app.wait_for("id:codescanner.by_rule")?;
        app.wait_for("id:codescanner.risk.high")?;
        assert_eq!(
            checked(&app, "id:codescanner.by_rule")?,
            Some(nsh_core::Checked::False)
        );
        app.type_text("id:codescanner.before", "x")?;

        // Escape cancels the sort menu and returns focus to its trigger, so
        // the next Tabs reach the direction button and the By Rule switch.
        app.press_key("tab")?;
        app.press_key("return")?;
        app.wait_for("id:codescanner.sort.menu")?;
        app.press_key("escape")?;
        app.wait_for_gone(
            "id:codescanner.sort.menu",
            std::time::Duration::from_secs(1),
        )?;
        app.press_key("tab")?;
        app.press_key("tab")?;
        app.press_key("space")?;
        app.wait_for("id:codescanner.rule.security/z-rule")?;
        app.wait_for("id:codescanner.rule.security/a-rule")?;
        app.wait_for("id:codescanner.rule.api/x-rule")?;
        assert_eq!(
            checked(&app, "id:codescanner.by_rule")?,
            Some(nsh_core::Checked::True)
        );
        wait_finding_order(&mut app, &[0, 4, 2, 1, 3])?;

        // Tab reaches the first rule header; Return collapses it and focus
        // returns to the rebuilt header so Return expands it again.
        app.press_key("tab")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:codescanner.rule.security/z-rule")?
                .expanded,
            Some(true)
        );
        app.press_key("return")?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:codescanner.rule.security/z-rule")?
                .expanded,
            Some(false)
        );
        app.wait_for("id:codescanner.finding.4")?;
        app.press_key("return")?;
        app.wait_for("id:codescanner.finding.0")?;
        assert_eq!(
            app.screen()
                .accessibility_state("id:codescanner.rule.security/z-rule")?
                .expanded,
            Some(true)
        );

        // Shift+Tab goes back to the switch; Return turns grouping off and
        // restores the risk group view.
        app.press_key("shift+tab")?;
        app.press_key("return")?;
        app.wait_for_gone(
            "id:codescanner.rule.security/z-rule",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:codescanner.risk.high")?;
        assert_eq!(
            checked(&app, "id:codescanner.by_rule")?,
            Some(nsh_core::Checked::False)
        );
        Ok(())
    }

    fn trace_step(file: &str, line: usize, column: usize, message: &str) -> CodeScannerTraceStep {
        CodeScannerTraceStep {
            message: message.into(),
            file: PathBuf::from(file),
            line,
            column,
        }
    }

    fn trace_finding(
        index: usize,
        rule: &str,
        category: CodeScannerCategory,
        risk: CodeScanRisk,
        file: &str,
        line: usize,
        execution_trace: Option<CodeScannerTrace>,
    ) -> CodeScannerFinding {
        CodeScannerFinding {
            rule: rule.into(),
            category,
            risk,
            title: format!("Finding {index}"),
            message: format!("Message {index}"),
            file: PathBuf::from(file),
            line,
            column: 1,
            end_line: line,
            end_column: 2,
            module: Some("entry".into()),
            snippet: format!("snippet {index}"),
            fix: None,
            reference: None,
            execution_trace,
        }
    }

    fn trace_report() -> CodeScannerReport {
        CodeScannerReport {
            root: PathBuf::new(),
            engine: "mock".into(),
            scanned_files: 4,
            duration_ms: 5,
            config: CodeScannerConfig::default(),
            findings: vec![
                trace_finding(
                    0,
                    "security/plaintext-http",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "entry/src/main/ets/pages/Index.ets",
                    42,
                    Some(CodeScannerTrace {
                        message: Some("Reported call chain".into()),
                        steps: vec![
                            trace_step(
                                "entry/src/main/ets/entryability/EntryAbility.ets",
                                12,
                                3,
                                "Page created",
                            ),
                            trace_step("entry/src/main/ets/pages/Index.ets", 42, 5, "HTTP request"),
                        ],
                    }),
                ),
                trace_finding(
                    1,
                    "privacy/clipboard-access",
                    CodeScannerCategory::PrivacyCompliance,
                    CodeScanRisk::Medium,
                    "entry/src/main/ets/pages/Other.ets",
                    7,
                    None,
                ),
                trace_finding(
                    2,
                    "security/insecure-crypto",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "entry/src/main/ets/pages/Crypto.ets",
                    9,
                    Some(CodeScannerTrace {
                        message: None,
                        steps: vec![trace_step(
                            "entry/src/main/ets/pages/Crypto.ets",
                            9,
                            2,
                            "Cipher creation",
                        )],
                    }),
                ),
                trace_finding(
                    3,
                    "api/deprecated-api",
                    CodeScannerCategory::ApiCompliance,
                    CodeScanRisk::Low,
                    "entry/src/main/ets/pages/Legacy.ets",
                    3,
                    Some(CodeScannerTrace {
                        message: Some("Engine supplied no locations".into()),
                        steps: Vec::new(),
                    }),
                ),
            ],
            warnings: Vec::new(),
        }
    }

    #[test]
    fn trace_location_resolves_relative_cross_file_and_external_paths() {
        let project = Path::new("/work/app");
        let local = trace_location(
            Path::new("/work/app"),
            project,
            Path::new("entry/src/main/ets/EntryAbility.ets"),
        );
        assert_eq!(
            local.file,
            PathBuf::from("/work/app/entry/src/main/ets/EntryAbility.ets")
        );
        assert_eq!(local.display, "entry/src/main/ets/EntryAbility.ets");

        let inside = trace_location(
            Path::new("/work/app"),
            project,
            Path::new("/work/app/entry/src/main/ets/Index.ets"),
        );
        assert_eq!(
            inside.file,
            PathBuf::from("/work/app/entry/src/main/ets/Index.ets")
        );
        assert_eq!(inside.display, "entry/src/main/ets/Index.ets");

        let external = trace_location(
            Path::new("/work/app"),
            project,
            Path::new("/opt/shared/Lib.ets"),
        );
        assert_eq!(external.file, PathBuf::from("/opt/shared/Lib.ets"));
        assert_eq!(external.display, "/opt/shared/Lib.ets");

        let fallback = trace_location(Path::new(""), project, Path::new("common/B.ets"));
        assert_eq!(fallback.file, PathBuf::from("/work/app/common/B.ets"));
        assert_eq!(fallback.display, "common/B.ets");

        let relative_only = trace_location(Path::new(""), Path::new(""), Path::new("entry/C.ets"));
        assert_eq!(relative_only.file, PathBuf::from("entry/C.ets"));
        assert_eq!(relative_only.display, "entry/C.ets");
    }

    #[test]
    fn finding_navigation_follows_displayed_order() {
        let navigation = finding_navigation(&[2, 0, 1]);
        let second = navigation.get(&2).unwrap();
        assert_eq!(second.first, Some(2));
        assert_eq!(second.prev, None);
        assert_eq!(second.next, Some(0));
        let middle = navigation.get(&0).unwrap();
        assert_eq!(middle.prev, Some(2));
        assert_eq!(middle.next, Some(1));
        let last = navigation.get(&1).unwrap();
        assert_eq!(last.last, Some(1));
        assert_eq!(last.prev, Some(0));
        assert_eq!(last.next, None);
        assert!(finding_navigation(&[]).is_empty());
    }

    #[component]
    fn TracePanelHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::seed_project_root(PathBuf::new());
        state().set(State {
            report: Some(Arc::new(trace_report())),
            sort_field: ScannerSortField::File,
            sort_direction: SortDirection::Ascending,
            ..Default::default()
        });
        view().size_full().flex_col().child(panel())
    }

    #[test]
    fn trace_detail_shows_reported_paths_and_clears_stale_selection() -> Result<(), String> {
        let _restore = install(true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<TracePanelHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(1200.), px(760.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.panel")?;
        app.wait_for("id:codescanner.trace.header")?;
        app.wait_for("id:codescanner.trace.empty")?;
        app.wait_for("Select a finding to inspect its details.")?;
        app.wait_for("Select a finding to view its execution trace.")?;
        assert_eq!(app.screen().count("id:codescanner.trace.count")?, 0);

        app.press("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.trace.steps")?;
        app.wait_for("Reported call chain")?;
        wait_control_label(&mut app, "id:codescanner.trace.count", "2")?;
        wait_control_label(
            &mut app,
            "id:codescanner.trace.step.0",
            "Page created [entry/src/main/ets/entryability/EntryAbility.ets][12, 3]",
        )?;
        wait_control_label(
            &mut app,
            "id:codescanner.trace.step.1",
            "HTTP request [entry/src/main/ets/pages/Index.ets][42, 5]",
        )?;
        app.wait_for("Message 0")?;

        // Selecting a finding without a trace clears both old steps and badge.
        app.press("id:codescanner.finding.1")?;
        app.wait_for("id:codescanner.trace.missing")?;
        app.wait_for("No execution trace was reported for this finding.")?;
        app.wait_for_gone(
            "id:codescanner.trace.step.0",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for_gone(
            "id:codescanner.trace.steps",
            std::time::Duration::from_secs(1),
        )?;
        assert_eq!(app.screen().count("id:codescanner.trace.count")?, 0);
        app.wait_for("Message 1")?;

        // A new trace replaces the previous path; an empty engine trace is
        // reported as missing instead of inventing a location.
        app.press("id:codescanner.finding.2")?;
        app.wait_for("id:codescanner.trace.steps")?;
        wait_control_label(&mut app, "id:codescanner.trace.count", "1")?;
        wait_control_label(
            &mut app,
            "id:codescanner.trace.step.0",
            "Cipher creation [entry/src/main/ets/pages/Crypto.ets][9, 2]",
        )?;
        app.wait_for_gone(
            "id:codescanner.trace.missing",
            std::time::Duration::from_secs(1),
        )?;
        app.press("id:codescanner.finding.3")?;
        app.wait_for("id:codescanner.trace.missing")?;
        app.wait_for_gone(
            "id:codescanner.trace.step.0",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("Message 3")
    }

    #[test]
    fn trace_detail_tracks_sort_group_and_filters_without_stale_paths() -> Result<(), String> {
        let _restore = install(true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<TracePanelHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(1200.), px(800.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.panel")?;
        app.press("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.trace.step.1")?;
        assert!(app.screen().selected("id:codescanner.finding.0")?);

        // Changing sort direction keeps the selected finding, trace and details.
        app.press("id:codescanner.sort.direction")?;
        wait_control_label(&mut app, "id:codescanner.sort.direction", "Descending")?;
        app.wait_for("Message 0")?;
        app.wait_for("id:codescanner.trace.step.1")?;
        assert!(app.screen().selected("id:codescanner.finding.0")?);

        // Grouping and collapsing rebuilds rows but keeps the selected trace.
        app.press("id:codescanner.by_rule")?;
        app.wait_for("id:codescanner.rule.security/plaintext-http")?;
        app.wait_for("id:codescanner.trace.step.0")?;
        app.press("id:codescanner.rule.security/plaintext-http")?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:codescanner.trace.step.0")?;
        app.wait_for("Message 0")?;
        app.press("id:codescanner.rule.security/plaintext-http")?;
        app.wait_for("id:codescanner.finding.0")?;
        assert!(app.screen().selected("id:codescanner.finding.0")?);
        app.wait_for("id:codescanner.trace.step.1")?;

        // A category filter that hides the finding clears the detail and trace.
        app.press("id:codescanner.filter.privacy")?;
        app.wait_for_gone(
            "id:codescanner.trace.steps",
            std::time::Duration::from_secs(1),
        )?;
        app.wait_for("id:codescanner.trace.empty")?;
        app.wait_for_gone(
            "id:codescanner.finding.0",
            std::time::Duration::from_secs(1),
        )?;
        assert_eq!(app.screen().count("id:codescanner.trace.count")?, 0);
        assert!(app.screen().selected("id:codescanner.filter.privacy")?);

        // Re-showing the row does not revive the stale selection; selecting the
        // other traced finding shows only its path.
        app.press("id:codescanner.filter.all")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.trace.empty")?;
        app.press("id:codescanner.finding.2")?;
        app.wait_for("id:codescanner.trace.step.0")?;
        wait_control_label(
            &mut app,
            "id:codescanner.trace.step.0",
            "Cipher creation [entry/src/main/ets/pages/Crypto.ets][9, 2]",
        )?;
        app.wait_for("Message 2")
    }

    #[component]
    fn TraceKeyboardHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::seed_project_root(PathBuf::new());
        let report = CodeScannerReport {
            root: PathBuf::new(),
            engine: "mock".into(),
            scanned_files: 2,
            duration_ms: 1,
            config: CodeScannerConfig::default(),
            findings: vec![
                trace_finding(
                    0,
                    "security/plaintext-http",
                    CodeScannerCategory::Security,
                    CodeScanRisk::High,
                    "active.ets",
                    4,
                    Some(CodeScannerTrace {
                        message: Some("Reported path".into()),
                        steps: vec![
                            trace_step("inactive.rs", 20, 4, "First step"),
                            trace_step("active.ets", 4, 1, "Second step"),
                        ],
                    }),
                ),
                trace_finding(
                    1,
                    "privacy/clipboard-access",
                    CodeScannerCategory::PrivacyCompliance,
                    CodeScanRisk::Medium,
                    "zzz.ets",
                    2,
                    None,
                ),
            ],
            warnings: Vec::new(),
        };
        state().set(State {
            report: Some(Arc::new(report)),
            sort_field: ScannerSortField::File,
            sort_direction: SortDirection::Ascending,
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(text_field().auto_focus(true).test_id("codescanner.before"))
            .child(text(|| {
                format!("active {:?}", crate::store::active_file_path())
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
                            .child(results_body()),
                    )
                    .child(
                        view()
                            .w(px(320.))
                            .flex_shrink_0()
                            .h_full()
                            .border_l_1()
                            .border_color(|| theme().border)
                            .child(scroll().size_full().child(detail_pane())),
                    ),
            )
    }

    #[test]
    fn trace_keyboard_enters_navigates_actions_and_escape_returns_to_finding() -> Result<(), String>
    {
        let _restore = install(true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<TraceKeyboardHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(1100.), px(680.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.before")?;
        app.wait_for("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.finding.1")?;
        app.type_text("id:codescanner.before", "x")?;

        // Tab reaches the first finding row; Right selects it and focuses the
        // first reported trace step.
        app.press_key("tab")?;
        app.press_key("right")?;
        app.wait_for("id:codescanner.trace.step.1")?;
        assert!(app.screen().selected("id:codescanner.finding.0")?);

        // Down/Up move between trace steps; Return opens the focused step.
        app.press_key("down")?;
        app.press_key("up")?;
        app.press_key("return")?;
        app.wait_for("active Some(\"inactive.rs\")")?;

        app.press_key("down")?;
        app.press_key("return")?;
        app.wait_for("active Some(\"active.ets\")")?;

        // Escape leaves the trace and returns focus to the selected finding;
        // Down then moves selection to the next finding and clears the trace.
        app.press_key("escape")?;
        app.press_key("down")?;
        app.wait_until(
            "selection moves to second finding",
            std::time::Duration::from_secs(1),
            |screen| screen.selected("id:codescanner.finding.1").unwrap_or(false),
        )?;
        app.wait_for("id:codescanner.trace.missing")?;
        Ok(())
    }

    #[component]
    fn TraceOpenHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        crate::store::seed_plugin_editor();
        crate::store::seed_project_root(PathBuf::new());
        let report = CodeScannerReport {
            root: PathBuf::new(),
            engine: "mock".into(),
            scanned_files: 1,
            duration_ms: 1,
            config: CodeScannerConfig::default(),
            findings: vec![trace_finding(
                0,
                "security/plaintext-http",
                CodeScannerCategory::Security,
                CodeScanRisk::High,
                "active.ets",
                4,
                Some(CodeScannerTrace {
                    message: None,
                    steps: vec![
                        trace_step("missing/NotThere.ets", 8, 2, "Missing step"),
                        trace_step("inactive.rs", 11, 1, "Indexed step"),
                    ],
                }),
            )],
            warnings: Vec::new(),
        };
        state().set(State {
            report: Some(Arc::new(report)),
            ..Default::default()
        });
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                format!("active {:?}", crate::store::active_file_path())
            }))
            .child(panel())
    }

    #[test]
    fn trace_step_reports_unopenable_source_and_clears_error_after_success() -> Result<(), String> {
        let _restore = install(true);
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<TraceOpenHarness>());
        cfg.environment.os = nsh_core::platform::Os::MacOs;
        cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
        cfg.viewport = Size::new(px(1100.), px(680.));
        let mut app = Headless::start(cfg).unwrap();
        app.wait_for("id:codescanner.panel")?;
        app.press("id:codescanner.finding.0")?;
        app.wait_for("id:codescanner.trace.step.1")?;

        app.press("id:codescanner.trace.step.0")?;
        app.wait_for("Could not open source location: missing/NotThere.ets")?;
        app.wait_for("active Some(\"active.ets\")")?;

        app.press("id:codescanner.trace.step.1")?;
        app.wait_for("active Some(\"inactive.rs\")")?;
        app.wait_for_gone(
            "Could not open source location: missing/NotThere.ets",
            std::time::Duration::from_secs(1),
        )
    }

    struct ConfigurableScannerLsp {
        status: std::sync::Mutex<CodeScannerAvailability>,
        outcome: std::sync::Mutex<Option<CoreResult<CodeScannerReport>>>,
        gate: std::sync::Mutex<Option<(Arc<AtomicBool>, Arc<AtomicBool>)>>,
        requests: std::sync::Mutex<Vec<CodeScanRequest>>,
    }

    impl ConfigurableScannerLsp {
        fn with_status(status: CodeScannerAvailability) -> Self {
            Self {
                status: std::sync::Mutex::new(status),
                outcome: std::sync::Mutex::new(None),
                gate: std::sync::Mutex::new(None),
                requests: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    impl LspService for ConfigurableScannerLsp {
        fn name(&self) -> &'static str {
            "configurable-code-scanner"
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
            self.status.lock().unwrap().clone()
        }

        fn scan_code(
            &self,
            request: &CodeScanRequest,
            cancel: &AtomicBool,
        ) -> CoreResult<CodeScannerReport> {
            self.requests.lock().unwrap().push(request.clone());
            let gate = self.gate.lock().unwrap().clone();
            if let Some((started, release)) = gate {
                started.store(true, Ordering::Release);
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while !release.load(Ordering::Acquire)
                    && !cancel.load(Ordering::Acquire)
                    && std::time::Instant::now() < deadline
                {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            if let Some(res) = self.outcome.lock().unwrap().take() {
                return res;
            }
            Ok(mock_report())
        }
    }

    fn seeded_linter_diagnostics() -> Vec<Diagnostic> {
        vec![Diagnostic {
            file: PathBuf::from("active.ets"),
            line: 2,
            column: 1,
            severity: open_deveco_core::DiagnosticSeverity::Warning,
            message: "Existing Linter warning stays intact".into(),
            code: Some("linter-keep".into()),
            range: None,
        }]
    }

    #[test]
    fn entry_points_separate_codescanner_and_codelinter_across_locales_and_refresh_availability()
    -> Result<(), String> {
        #[component]
        fn EntryProbe() -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::i18n::init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();
            crate::store::seed_project_root(PathBuf::from("/tmp/open-deveco-scanner-entry"));
            for lang in [
                LanguageOption::En,
                LanguageOption::ZhCn,
                LanguageOption::ZhTw,
                LanguageOption::Ru,
            ] {
                crate::i18n::apply_locale(lang);
                assert_ne!(
                    BottomTab::CodeScanner.i18n_key(),
                    BottomTab::CodeLinter.i18n_key()
                );
                let scanner_label = tr(BottomTab::CodeScanner.i18n_key())();
                let linter_label = tr(BottomTab::CodeLinter.i18n_key())();
                assert_ne!(scanner_label, linter_label);
                assert_eq!(scanner_label, "CodeScanner");
            }
            crate::i18n::apply_locale(LanguageOption::En);
            store::select_bottom_stripe_tab(BottomTab::CodeScanner);
            view()
                .size_full()
                .flex_col()
                .child(text(|| {
                    format!(
                        "tabs={}:{}",
                        BottomTab::CodeScanner.visible(),
                        BottomTab::CodeLinter.visible()
                    )
                }))
                .child(secondary_button("Simulate SDK Change", || {
                    store::set_draft_sdk_path("/tmp/harmony-sdk".into());
                    store::apply_toolchain_draft();
                }))
                .child(view().flex_1().min_h(px(0.)).child(panel()))
        }

        let original = crate::services::app_services();
        let _restore = Restore(original.clone());
        let lsp = Arc::new(ConfigurableScannerLsp::with_status(
            CodeScannerAvailability::default(),
        ));
        let mut services = crate::services::test_services();
        services.lsp = lsp.clone();
        set_app_services(services);

        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<EntryProbe>());
        cfg.viewport = Size::new(px(1020.), px(640.));
        let mut app = Headless::start(cfg).unwrap();
        // Direct panel mount refreshes availability immediately without calling open_config or scan.
        app.wait_for("id:codescanner.setup_guidance")?;
        app.wait_for("id:codescanner.setup_sdk")?;
        app.wait_for("id:codescanner.no_engine")?;
        app.wait_for("tabs=true:false")?;

        // Switching backend availability + updating toolchain re-probes availability reactively.
        *lsp.status.lock().unwrap() = CodeScannerAvailability {
            builtin_available: true,
            sdk_available: true,
            sdk_root: Some(PathBuf::from("/tmp/harmony-sdk")),
            external_tool: Some(PathBuf::from("/tmp/harmony-sdk/codescanner")),
            external_available: true,
            warnings: Vec::new(),
        };
        app.press("Simulate SDK Change")?;
        app.wait_for("External CodeScanner tool detected: /tmp/harmony-sdk/codescanner")?;
        app.wait_for_gone(
            "id:codescanner.setup_guidance",
            std::time::Duration::from_secs(1),
        )?;
        app.press("id:codescanner.config")?;
        app.wait_for("id:codescanner.dialog")?;
        app.wait_for("Built-in static analyzer ready.")?;
        app.wait_for("External CodeScanner tool detected: /tmp/harmony-sdk/codescanner")
    }

    #[test]
    fn missing_engine_cancel_and_failure_never_show_false_pass_or_touch_linter_diagnostics_light_and_dark()
    -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = Restore(original);
        let lsp = Arc::new(ConfigurableScannerLsp::with_status(
            CodeScannerAvailability::default(),
        ));
        let mut services = crate::services::test_services();
        services.lsp = lsp.clone();
        set_app_services(services);

        fn render_suite(mode: open_deveco_core::ThemeMode) -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::theme::preview(
                open_deveco_core::ThemeSettings {
                    mode,
                    ..Default::default()
                },
                None,
            );
            crate::i18n::init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();
            crate::store::seed_project_root(PathBuf::from("/tmp/open-deveco-scanner-falsepass"));
            crate::store::seed_active_diagnostics(seeded_linter_diagnostics());
            view()
                .size_full()
                .flex_col()
                .child(text(|| {
                    format!(
                        "sdk_modal={}:{:?}",
                        store::show_settings_modal(),
                        store::settings_page()
                    )
                }))
                .child(text(|| {
                    format!("linter={}", store::active_file_diagnostics().len())
                }))
                .child(panel())
        }

        #[component]
        fn LightSuite() -> impl IntoElement {
            render_suite(open_deveco_core::ThemeMode::Light)
        }

        #[component]
        fn DarkSuite() -> impl IntoElement {
            render_suite(open_deveco_core::ThemeMode::Dark)
        }

        for mode in [
            open_deveco_core::ThemeMode::Light,
            open_deveco_core::ThemeMode::Dark,
        ] {
            *lsp.status.lock().unwrap() = CodeScannerAvailability::default();
            *lsp.outcome.lock().unwrap() = None;
            *lsp.gate.lock().unwrap() = None;
            let root = match mode {
                open_deveco_core::ThemeMode::Dark => nsh_testing::windowed_root::<DarkSuite>(),
                _ => nsh_testing::windowed_root::<LightSuite>(),
            };
            let mut cfg = EngineConfig::new(root);
            cfg.viewport = Size::new(px(1060.), px(720.));
            let mut app = Headless::start(cfg).unwrap();

            // 1. Missing engine renders setup guidance + SDK button and zero false-pass output.
            app.wait_for("id:codescanner.setup_guidance")?;
            app.wait_for("id:codescanner.no_engine")?;
            app.wait_for("linter=1")?;
            assert!(app.screen().layout("id:codescanner.clean")?.is_none());

            app.press("id:codescanner.setup_sdk")?;
            app.wait_for("sdk_modal=true:Sdk")?;

            app.press("id:codescanner.scan")?;
            app.wait_for("CodeScanner backend is unavailable.")?;
            app.wait_for("id:codescanner.no_engine")?;
            assert!(app.screen().layout("id:codescanner.clean")?.is_none());
            app.wait_for("linter=1")?;

            // 2. Mid-scan cancel stops without applying partial or clean 0-finding results.
            *lsp.status.lock().unwrap() = CodeScannerAvailability {
                builtin_available: true,
                sdk_available: true,
                sdk_root: Some(PathBuf::from("/tmp/sdk")),
                external_tool: Some(PathBuf::from("/tmp/sdk/scanner")),
                external_available: true,
                warnings: Vec::new(),
            };
            let started = Arc::new(AtomicBool::new(false));
            let release = Arc::new(AtomicBool::new(false));
            *lsp.gate.lock().unwrap() = Some((started.clone(), release.clone()));
            *lsp.outcome.lock().unwrap() = Some(Ok(CodeScannerReport {
                root: PathBuf::from("/tmp/open-deveco-scanner-falsepass"),
                engine: "mock".into(),
                scanned_files: 1,
                duration_ms: 1,
                config: CodeScannerConfig::default(),
                findings: Vec::new(),
                warnings: Vec::new(),
            }));
            app.press("id:codescanner.scan")?;
            let start_deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
            while !started.load(Ordering::Acquire) {
                if std::time::Instant::now() >= start_deadline {
                    return Err("gated scan started never happened".to_owned());
                }
                let _ = app.next_change(std::time::Duration::from_millis(20));
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            app.press("id:codescanner.stop")?;
            app.wait_for("Scan cancelled")?;
            app.wait_for("id:codescanner.scan_incomplete")?;
            release.store(true, Ordering::Release);
            let _ = app.next_change(std::time::Duration::from_millis(50));
            assert!(app.screen().layout("id:codescanner.clean")?.is_none());
            app.wait_for("linter=1")?;

            // 3. Scan engine error never displays a false-pass clean state or clears linter diagnostics.
            *lsp.gate.lock().unwrap() = None;
            *lsp.outcome.lock().unwrap() = Some(Err(CoreError::InvalidInput(
                "scanner process exited".into(),
            )));
            app.press("id:codescanner.scan")?;
            app.wait_for("id:codescanner.scan_incomplete")?;
            app.wait_for("invalid input: scanner process exited")?;
            assert!(app.screen().layout("id:codescanner.clean")?.is_none());
            app.wait_for("linter=1")?;

            // 4. Genuine completed scan with 0 findings shows explicit clean-report state.
            *lsp.outcome.lock().unwrap() = Some(Ok(CodeScannerReport {
                root: PathBuf::from("/tmp/open-deveco-scanner-falsepass"),
                engine: "mock".into(),
                scanned_files: 3,
                duration_ms: 5,
                config: CodeScannerConfig::default(),
                findings: Vec::new(),
                warnings: Vec::new(),
            }));
            app.press("id:codescanner.scan")?;
            app.wait_for("id:codescanner.clean")?;
            app.wait_for("linter=1")?;
        }
        Ok(())
    }

    #[test]
    fn scan_scope_jump_and_panel_escape_preserve_results_across_light_and_dark()
    -> Result<(), String> {
        let timeout = std::time::Duration::from_secs(2);
        let original = crate::services::app_services();
        let _restore = Restore(original);
        let lsp = Arc::new(ConfigurableScannerLsp::with_status(
            CodeScannerAvailability {
                builtin_available: true,
                sdk_available: true,
                sdk_root: Some(PathBuf::from("/tmp/sdk")),
                external_tool: Some(PathBuf::from("/tmp/sdk/scanner")),
                external_available: true,
                warnings: Vec::new(),
            },
        ));
        let mut services = crate::services::test_services();
        services.lsp = lsp.clone();
        set_app_services(services);

        fn render_suite(mode: open_deveco_core::ThemeMode) -> impl IntoElement {
            crate::projects::test_scope();
            crate::theme::apply_ide_theme();
            crate::theme::preview(
                open_deveco_core::ThemeSettings {
                    mode,
                    ..Default::default()
                },
                None,
            );
            crate::i18n::init_i18n(LanguageOption::En);
            crate::plugins::initialize();
            crate::store::seed_plugin_editor();
            crate::store::seed_project_root(PathBuf::from("/tmp/open-deveco-scanner-nav"));
            view()
                .size_full()
                .flex_col()
                .child(text(|| {
                    format!(
                        "active={:?} hasz={}",
                        crate::store::active_file_path(),
                        crate::store::active_content().contains('z')
                    )
                }))
                .child(view().h(px(140.)).child(crate::editor::editor_pane()))
                .child(view().flex_1().min_h(px(0.)).child(panel()))
        }

        #[component]
        fn LightNavSuite() -> impl IntoElement {
            render_suite(open_deveco_core::ThemeMode::Light)
        }

        #[component]
        fn DarkNavSuite() -> impl IntoElement {
            render_suite(open_deveco_core::ThemeMode::Dark)
        }

        for mode in [
            open_deveco_core::ThemeMode::Light,
            open_deveco_core::ThemeMode::Dark,
        ] {
            lsp.requests.lock().unwrap().clear();
            let root = match mode {
                open_deveco_core::ThemeMode::Dark => nsh_testing::windowed_root::<DarkNavSuite>(),
                _ => nsh_testing::windowed_root::<LightNavSuite>(),
            };
            let mut cfg = EngineConfig::new(root);
            cfg.environment.os = nsh_core::platform::Os::MacOs;
            cfg.environment.idiom = nsh_core::platform::Idiom::Desktop;
            cfg.viewport = Size::new(px(1100.), px(760.));
            let mut app = Headless::start(cfg).unwrap();
            app.wait_for("id:codescanner.panel")?;

            // Save scan scope (exclude pattern), verify Escape cancels edits cleanly without saving.
            app.press("id:codescanner.config")?;
            app.wait_for("id:codescanner.dialog")?;
            app.type_text("id:codescanner.exclude", "**/generated/**")?;
            app.press("id:codescanner.config.save")?;
            app.wait_for_gone("id:codescanner.dialog", timeout)?;

            app.press("id:codescanner.config")?;
            app.wait_for("id:codescanner.dialog")?;
            app.type_text("id:codescanner.exclude", "\n**/temp/**")?;
            app.press_key("escape")?;
            app.wait_for_gone("id:codescanner.dialog", timeout)?;

            // Run scan -> verify saved exclude scope used (cancelled draft ignored).
            *lsp.outcome.lock().unwrap() = Some(Ok(CodeScannerReport {
                root: PathBuf::new(),
                engine: "mock".into(),
                scanned_files: 2,
                duration_ms: 4,
                config: CodeScannerConfig::default(),
                findings: vec![CodeScannerFinding {
                    rule: "security/plaintext-http".into(),
                    category: CodeScannerCategory::Security,
                    risk: CodeScanRisk::High,
                    title: "Plaintext HTTP".into(),
                    message: "Use HTTPS".into(),
                    file: PathBuf::from("inactive.rs"),
                    line: 3,
                    column: 1,
                    end_line: 3,
                    end_column: 5,
                    module: Some("entry".into()),
                    snippet: "http://example.com".into(),
                    fix: None,
                    reference: None,
                    execution_trace: None,
                }],
                warnings: Vec::new(),
            }));
            app.press("id:codescanner.scan")?;
            app.wait_for("id:codescanner.finding.0")?;
            assert_eq!(
                lsp.requests.lock().unwrap().last().unwrap().config.exclude,
                vec!["**/generated/**".to_owned()]
            );

            // Jump to source navigates active editor to finding file; panel Escape returns to editor
            // while keeping scan results intact.
            app.press("id:codescanner.finding.0")?;
            app.wait_for("id:codescanner.source")?;
            app.press("id:codescanner.source")?;
            app.wait_for("active=Some(\"inactive.rs\") hasz=false")?;

            app.press("id:codescanner.finding.0")?;
            app.wait_for("id:codescanner.details")?;
            app.press_key("escape")?;
            app.wait_for("id:codescanner.finding.0")?;
            app.wait_for("id:codescanner.details")?;
            app.press_key("z")?;
            app.wait_for("active=Some(\"inactive.rs\") hasz=true")?;
        }
        Ok(())
    }
}
