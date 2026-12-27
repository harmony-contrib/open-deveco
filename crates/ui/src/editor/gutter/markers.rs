//! Gutter run/debug, preview, navigation and linter icons. Every marker type
//! owns a dedicated column so hit areas never overlap line numbers, fold
//! controls, breakpoints or the Git change strip.
use super::*;
use crate::{
    controls::hint_tooltip,
    plugins::annotations::{
        PluginGutterMarker, invoke_gutter_command, navigate_gutter_location, render_gutter_popover,
    },
};
use nsh_core::element::ImageSrc;
use open_deveco_core::{
    BreakpointRuntimeStatus, Diagnostic, DiagnosticSeverity, GutterNavigationKind,
    GutterNavigationMarker, GutterPreviewKind, GutterPreviewMarker, GutterTarget, GutterTestMarker,
    SourceBreakpoint, TestStatus, TextPosition, TextRange,
};
use std::collections::BTreeMap;

const ICON: f32 = 16.;

#[derive(Clone, PartialEq)]
struct TestRow {
    marker: GutterTestMarker,
    path: PathBuf,
    top: Points,
    status: Option<TestStatus>,
}

#[derive(Clone, PartialEq)]
struct PreviewRow {
    marker: GutterPreviewMarker,
    path: PathBuf,
    top: Points,
}

#[derive(Clone, PartialEq)]
struct NavRow {
    marker: GutterNavigationMarker,
    top: Points,
}

#[derive(Clone, PartialEq)]
struct LintRow {
    line: u32,
    top: Points,
    severity: DiagnosticSeverity,
    message: String,
    code: Option<String>,
    range: TextRange,
}

#[derive(Clone, PartialEq)]
struct BreakpointRow {
    line: u32,
    top: Points,
    point: SourceBreakpoint,
    status: BreakpointRuntimeStatus,
}

#[derive(Clone, PartialEq)]
struct PluginRow {
    marker: PluginGutterMarker,
    top: Points,
}

fn breakpoint_priority(status: &BreakpointRuntimeStatus) -> u8 {
    match status {
        BreakpointRuntimeStatus::Failed { .. } => 0,
        BreakpointRuntimeStatus::Pending => 1,
        BreakpointRuntimeStatus::Unverified { .. } => 2,
        BreakpointRuntimeStatus::Verified { .. } => 3,
        BreakpointRuntimeStatus::Idle => 4,
        BreakpointRuntimeStatus::Disabled => 5,
    }
}

fn breakpoint_tooltip(point: &SourceBreakpoint, status: &BreakpointRuntimeStatus) -> String {
    let name = point
        .file
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let header = match point.column {
        Some(col) => format!("{name}:{}:{col}", point.line),
        None => format!("{name}:{}", point.line),
    };
    let Some(label) = store::breakpoint_status_label(status) else {
        return header;
    };
    let first = format!("{header} · {label}");
    match store::breakpoint_status_detail(status) {
        Some(detail) if !detail.is_empty() => format!("{first}\n{detail}"),
        _ => first,
    }
}

fn breakpoint_dot_color(point: &SourceBreakpoint) -> AdaptiveColor {
    if point.log_message.is_some() {
        crate::theme::success()
    } else if point.condition.is_some() || point.hit_condition.is_some() {
        crate::theme::warning()
    } else {
        theme().destructive
    }
}

fn breakpoint_glyph(point: &SourceBreakpoint, status: &BreakpointRuntimeStatus) -> AnyElement {
    let fill = breakpoint_dot_color(point);
    match status {
        BreakpointRuntimeStatus::Failed { .. } => view()
            .size(px(11.))
            .rounded_full()
            .border_1()
            .border_color(|| color(theme().destructive))
            .bg(|| theme().destructive.opacity(0.18))
            .items_center()
            .justify_center()
            .child(lucide_icon(Lucide::X, 7., || color(theme().destructive)))
            .into_element(),
        BreakpointRuntimeStatus::Unverified { .. } => view()
            .size(px(11.))
            .rounded_full()
            .border_1()
            .border_color(|| color(crate::theme::warning()))
            .bg(|| theme().background)
            .items_center()
            .justify_center()
            .child(lucide_icon(Lucide::TriangleExclamationPoint, 7., || {
                color(crate::theme::warning())
            }))
            .into_element(),
        BreakpointRuntimeStatus::Pending => view()
            .size(px(11.))
            .rounded_full()
            .border_1()
            .border_color(|| color(theme().muted_foreground))
            .bg(|| theme().background)
            .items_center()
            .justify_center()
            .child(lucide_icon(Lucide::Clock, 7., || {
                color(theme().muted_foreground)
            }))
            .into_element(),
        BreakpointRuntimeStatus::Disabled => view()
            .size(px(10.))
            .rounded_full()
            .border_1()
            .border_color(|| color(theme().muted_foreground))
            .bg(|| theme().background)
            .opacity(0.65)
            .into_element(),
        BreakpointRuntimeStatus::Verified { .. } => view()
            .relative()
            .size(px(12.))
            .items_center()
            .justify_center()
            .child(view().size(px(10.)).rounded_full().bg(move || color(fill)))
            .child(
                view()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(px(6.))
                    .rounded_full()
                    .bg(|| theme().background)
                    .items_center()
                    .justify_center()
                    .child(lucide_icon(Lucide::Check, 5., || {
                        color(crate::theme::success())
                    })),
            )
            .into_element(),
        BreakpointRuntimeStatus::Idle => view()
            .size(px(10.))
            .rounded_full()
            .bg(move || color(fill))
            .into_element(),
    }
}

fn breakpoint_icon(
    item: BreakpointRow,
    split: crate::store::GroupId,
    handle: Handle,
) -> AnyElement {
    let label = breakpoint_tooltip(&item.point, &item.status);
    let line1 = item.line;
    let line0 = line1.saturating_sub(1);
    button()
        .test_id(&format!("gutter-breakpoint-{line1}"))
        .w(px(ICON))
        .h(px(ICON))
        .rounded(px(3.))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .accessibility_label(SharedString::from(label.clone()))
        .tooltip(hint_tooltip(SharedString::from(label)))
        .on_press(move || {
            store::focus_group(split);
            if let Some(api) = handle.api::<EditorApi>() {
                api.focus();
            }
            if crate::workbench::shift_held() {
                store::toggle_breakpoint_enabled_at_line(line0);
            } else {
                store::toggle_breakpoint_at_line(line0);
            }
        })
        .child(breakpoint_glyph(&item.point, &item.status))
        .into_element()
}

fn status_key(status: TestStatus) -> &'static str {
    match status {
        TestStatus::Running => "testing.running",
        TestStatus::Failed => "testing.failed",
        TestStatus::Passed => "plugin_tools.passed",
        TestStatus::Skipped => "plugin_tools.skipped",
    }
}

fn status_dot_color(status: Option<TestStatus>) -> AdaptiveColor {
    match status {
        Some(TestStatus::Passed) => crate::theme::success(),
        Some(TestStatus::Failed) => theme().destructive,
        Some(TestStatus::Running) => crate::theme::link(),
        Some(TestStatus::Skipped) => theme().muted_foreground,
        None => AdaptiveColor::TRANSPARENT,
    }
}

fn popup_row<E: IntoElement>(
    leading: E,
    label: impl IntoReactive<SharedString>,
    detail: impl IntoReactive<SharedString>,
    run: impl Fn() + 'static,
) -> AnyElement {
    let label = label.into_reactive();
    let detail = detail.into_reactive();
    let detail_view = detail.clone();
    let has_detail = detail.map(|value| !value.is_empty());
    button()
        .w_full()
        .min_w(px(0.))
        .h(px(28.))
        .px_2()
        .flex_row()
        .items_center()
        .gap_2()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .on_press(run)
        .child(leading)
        .child(
            text(label)
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(px(12.))
                .text_color(|| theme().popover_foreground),
        )
        .child(when(
            move || has_detail.get(),
            move || {
                let detail = detail_view.clone();
                text(detail)
                    .truncate()
                    .text_size(px(11.))
                    .text_color(|| theme().muted_foreground)
            },
        ))
        .into_element()
}

fn test_menu(
    id: open_deveco_core::TestId,
    split: crate::store::GroupId,
    handle: Handle,
    opened: Signal<bool>,
    owner: Owner,
) -> impl IntoElement {
    let fire = move |mode: store::testing::Mode, target: open_deveco_core::TestId| {
        owner.run(move || {
            opened.set(false);
            store::focus_group(split);
            if let Some(api) = handle.api::<EditorApi>() {
                api.focus();
            }
            match mode {
                store::testing::Mode::Run => store::testing::run(target),
                store::testing::Mode::Debug => store::testing::debug(target),
                store::testing::Mode::Coverage => store::testing::cover(target),
            }
        });
    };
    let cancel = move || {
        owner.run(|| {
            opened.set(false);
            if let Some(api) = handle.api::<EditorApi>() {
                api.focus();
            }
        });
    };
    crate::controls::popup_key("escape", cancel);
    let run_id = id.clone();
    let debug_id = id.clone();
    let cover_id = id;
    view()
        .test_id("gutter-test-menu")
        .min_w(px(190.))
        .p_1()
        .flex_col()
        .gap_0p5()
        .child(popup_row(
            lucide_icon(Lucide::Play, 13., || color(crate::theme::success())),
            tr("plugin_tools.run_case"),
            SharedString::default(),
            move || fire(store::testing::Mode::Run, run_id.clone()),
        ))
        .child(popup_row(
            lucide_icon(Lucide::Bug, 13., || color(crate::theme::link())),
            tr("plugin_tools.debug_case"),
            SharedString::default(),
            move || fire(store::testing::Mode::Debug, debug_id.clone()),
        ))
        .child(popup_row(
            lucide_icon(Lucide::ChartNoAxesColumn, 13., || {
                color(crate::theme::link())
            }),
            tr("testing.with_coverage"),
            SharedString::default(),
            move || fire(store::testing::Mode::Coverage, cover_id.clone()),
        ))
}

fn test_icon(item: TestRow, split: crate::store::GroupId, handle: Handle) -> AnyElement {
    let owner = Owner::current();
    let opened = signal(false);
    let id = store::testing::gutter_target(&item.path, &item.marker);
    let label = {
        let base = format!("{} · {}", tr("testing.gutter_actions")(), item.marker.name);
        match item.status {
            Some(status) => format!("{base} · {}", nsh_core::t!(status_key(status))),
            None => base,
        }
    };
    let cancel = move || {
        owner.run(|| {
            opened.set(false);
            if let Some(api) = handle.api::<EditorApi>() {
                api.focus();
            }
        });
    };
    let open = move || owner.run(|| opened.set(true));
    let close = move || owner.run(|| opened.set(false));
    let status = item.status;
    let icon = view()
        .relative()
        .size(px(ICON))
        .items_center()
        .justify_center()
        .child(lucide_icon(Lucide::Play, 12., move || {
            color(crate::theme::success())
        }))
        .child(when(
            move || status.is_some(),
            move || {
                view()
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .size(px(6.))
                    .rounded_full()
                    .border_1()
                    .border_color(|| theme().background)
                    .bg(move || color(status_dot_color(status)))
            },
        ));
    let trigger = view()
        .test_id(&format!("gutter-test-{}", item.marker.line + 1))
        .role(AccessibilityRole::Button)
        .accessible(true)
        .focusable(true)
        .cursor_pointer()
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .size(px(ICON))
        .items_center()
        .justify_center()
        .label(SharedString::from(label.clone()))
        .tooltip(hint_tooltip(SharedString::from(label)))
        .child(icon);
    popup(Placement::Right)
        .open(move || Some(opened.get()))
        .on_open_change(move |e: &PopoverEvent| match e {
            PopoverEvent::OpenChange(true, _) => open(),
            PopoverEvent::OpenChange(false, OpenChangeReason::Cancel) => cancel(),
            PopoverEvent::OpenChange(false, _) => close(),
            _ => {}
        })
        .trigger(trigger)
        .child(when(
            move || opened.get(),
            move || test_menu(id.clone(), split, handle, opened, owner),
        ))
        .into_element()
}

fn preview_icon(item: PreviewRow, split: crate::store::GroupId) -> AnyElement {
    let marker = item.marker;
    let title = if marker.title.trim().is_empty() {
        marker.component.clone()
    } else {
        marker.title.clone()
    };
    let key = match marker.kind {
        GutterPreviewKind::Entry => "editor.gutter_preview_entry",
        GutterPreviewKind::Preview => "editor.gutter_preview",
    };
    let label = format!("{} · {}", tr(key)(), title);
    let path = item.path;
    let kind = match marker.kind {
        GutterPreviewKind::Entry => "entry",
        GutterPreviewKind::Preview => "preview",
    };
    button()
        .test_id(&format!("gutter-preview-{}-{kind}", marker.line + 1))
        .w(px(ICON))
        .h(px(ICON))
        .rounded(px(3.))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .accessibility_label(SharedString::from(label.clone()))
        .tooltip(hint_tooltip(SharedString::from(label)))
        .on_press(move || {
            store::focus_group(split);
            store::preview::request_target(
                path.clone(),
                marker.component.clone(),
                marker.title.clone(),
                marker.card,
            );
        })
        .child(lucide_icon(
            Lucide::Eye,
            12.,
            || color(crate::theme::link()),
        ))
        .into_element()
}

fn nav_key(kind: GutterNavigationKind) -> &'static str {
    match kind {
        GutterNavigationKind::Override => "editor.gutter_override",
        GutterNavigationKind::Implemented => "editor.gutter_implemented",
        GutterNavigationKind::Subclass => "editor.gutter_subclass",
        GutterNavigationKind::Supermethod => "editor.gutter_supermethod",
        GutterNavigationKind::Declaration => "editor.gutter_declaration",
        GutterNavigationKind::Definition => "editor.gutter_definition",
    }
}

fn nav_glyph(kind: GutterNavigationKind) -> Lucide {
    match kind {
        GutterNavigationKind::Override | GutterNavigationKind::Supermethod => Lucide::ArrowUp,
        GutterNavigationKind::Implemented | GutterNavigationKind::Subclass => Lucide::ArrowDown,
        GutterNavigationKind::Declaration | GutterNavigationKind::Definition => {
            Lucide::ArrowUpRight
        }
    }
}

fn jump_target(target: &GutterTarget) {
    let pos = target.range.start;
    store::open_diagnostic_location(
        target.file.clone(),
        pos.line.saturating_add(1),
        pos.column.saturating_add(1),
    );
}

fn target_detail(target: &GutterTarget) -> SharedString {
    let file = target
        .file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| target.file.display().to_string());
    format!("{}:{}", file, target.range.start.line + 1).into()
}

fn nav_picker(
    marker: GutterNavigationMarker,
    split: crate::store::GroupId,
    opened: Signal<bool>,
    owner: Owner,
) -> impl IntoElement {
    crate::controls::popup_key("escape", move || owner.run(|| opened.set(false)));
    let kind = marker.kind;
    let mut list = view()
        .test_id("gutter-nav-picker")
        .min_w(px(230.))
        .max_w(px(360.))
        .p_1()
        .flex_col()
        .gap_0p5();
    for target in marker.targets {
        let label = target.label.clone();
        let detail = target_detail(&target);
        let action = target;
        let run = move || {
            let action = action.clone();
            owner.run(move || {
                opened.set(false);
                store::focus_group(split);
                jump_target(&action);
            });
        };
        list = list.child(popup_row(
            lucide_icon(nav_glyph(kind), 13., || color(crate::theme::link())),
            SharedString::from(label),
            detail,
            run,
        ));
    }
    list
}

fn nav_icon(item: NavRow, split: crate::store::GroupId, handle: Handle) -> AnyElement {
    let marker = item.marker;
    let kind = marker.kind;
    let label = format!("{} · {}", tr(nav_key(kind))(), marker.label);
    let tint = move || match kind {
        GutterNavigationKind::Declaration | GutterNavigationKind::Definition => {
            color(theme().muted_foreground)
        }
        _ => color(crate::theme::link()),
    };
    let slot_kind = match kind {
        GutterNavigationKind::Declaration | GutterNavigationKind::Definition => "switch",
        _ => "nav",
    };
    let id = format!("gutter-{slot_kind}-{}", marker.line + 1);
    if marker.targets.len() <= 1 {
        let target = marker.targets.first().cloned();
        return button()
            .test_id(&id)
            .w(px(ICON))
            .h(px(ICON))
            .rounded(px(3.))
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .accessibility_label(SharedString::from(label.clone()))
            .tooltip(hint_tooltip(SharedString::from(label)))
            .on_press(move || {
                if let Some(target) = target.as_ref() {
                    store::focus_group(split);
                    jump_target(target);
                }
            })
            .child(lucide_icon(nav_glyph(kind), 12., tint))
            .into_element();
    }
    let owner = Owner::current();
    let opened = signal(false);
    let cancel = move || {
        owner.run(|| {
            opened.set(false);
            if let Some(api) = handle.api::<EditorApi>() {
                api.focus();
            }
        });
    };
    let open = move || owner.run(|| opened.set(true));
    let close = move || owner.run(|| opened.set(false));
    let multi_label = format!("{} ({})", label, marker.targets.len());
    let trigger = view()
        .test_id(&id)
        .role(AccessibilityRole::Button)
        .accessible(true)
        .focusable(true)
        .cursor_pointer()
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .size(px(ICON))
        .items_center()
        .justify_center()
        .label(SharedString::from(multi_label.clone()))
        .tooltip(hint_tooltip(SharedString::from(multi_label)))
        .child(lucide_icon(nav_glyph(kind), 12., tint));
    popup(Placement::Right)
        .open(move || Some(opened.get()))
        .on_open_change(move |e: &PopoverEvent| match e {
            PopoverEvent::OpenChange(true, _) => open(),
            PopoverEvent::OpenChange(false, OpenChangeReason::Cancel) => cancel(),
            PopoverEvent::OpenChange(false, _) => close(),
            _ => {}
        })
        .trigger(trigger)
        .child(when(
            move || opened.get(),
            move || nav_picker(marker.clone(), split, opened, owner),
        ))
        .into_element()
}

fn lint_icon(item: LintRow, split: crate::store::GroupId) -> AnyElement {
    let tint = match item.severity {
        DiagnosticSeverity::Error => theme().destructive,
        DiagnosticSeverity::Warning => crate::theme::warning(),
        DiagnosticSeverity::Information | DiagnosticSeverity::Hint => crate::theme::link(),
    };
    let label = format!("{}\n{}", item.message, tr("editor.gutter_linter_fix")());
    let range = item.range;
    let line = item.line;
    button()
        .test_id(&format!("gutter-linter-{}", line + 1))
        .w(px(ICON))
        .h(px(ICON))
        .rounded(px(3.))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .accessibility_label(SharedString::from(item.message.clone()))
        .tooltip(hint_tooltip(SharedString::from(label)))
        .on_press(move || {
            store::focus_group(split);
            store::request_code_actions(range);
        })
        .child(lucide_icon(
            Lucide::CircleExclamationPoint,
            12.,
            move || color(tint),
        ))
        .into_element()
}

fn diagnostic_matches(diagnostic: &Diagnostic, path: &std::path::Path) -> bool {
    diagnostic.file == path
        || path.ends_with(&diagnostic.file)
        || diagnostic
            .file
            .file_name()
            .is_some_and(|name| path.file_name().is_some_and(|other| other == name))
}

fn diagnostic_range(diagnostic: &Diagnostic) -> TextRange {
    diagnostic.range.unwrap_or_else(|| {
        let line = diagnostic.line.saturating_sub(1);
        let column = diagnostic.column.saturating_sub(1);
        let pos = TextPosition { line, column };
        TextRange {
            start: pos,
            end: pos,
        }
    })
}

fn severity_rank(severity: DiagnosticSeverity) -> u8 {
    match severity {
        DiagnosticSeverity::Error => 0,
        DiagnosticSeverity::Warning => 1,
        DiagnosticSeverity::Information => 2,
        DiagnosticSeverity::Hint => 3,
    }
}

fn nav_slot(kind: GutterNavigationKind) -> usize {
    match kind {
        GutterNavigationKind::Declaration | GutterNavigationKind::Definition => SLOT_CPP,
        _ => SLOT_NAV,
    }
}

// Column occupancy belongs to the document, never to the visible rows.
// Only colors are discovered while scrolling and need a permanent slot.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Columns([bool; SLOTS]);

impl Columns {
    fn before(self, slot: usize) -> usize {
        self.0[..slot].iter().filter(|used| **used).count()
    }
}

#[derive(Clone, Copy)]
pub(in crate::editor) struct Layout {
    pub(super) split: store::GroupId,
    columns: Memo<Columns>,
    lints: Memo<Vec<LintRow>>,
}

impl Layout {
    pub(in crate::editor) fn new(
        split: store::GroupId,
        has_breakpoints: impl Fn() -> bool + 'static,
    ) -> Self {
        let lints = computed(move || {
            let Some(path) = store::pane_path(split) else {
                return Vec::new();
            };
            let mut chosen: BTreeMap<u32, LintRow> = BTreeMap::new();
            let mut consider = |diagnostic: &Diagnostic| {
                if !diagnostic_matches(diagnostic, &path) || diagnostic.line == 0 {
                    return;
                }
                let line = diagnostic.line.saturating_sub(1);
                let row = LintRow {
                    line,
                    top: px(0.),
                    severity: diagnostic.severity,
                    message: diagnostic.message.clone(),
                    code: diagnostic.code.clone(),
                    range: diagnostic_range(diagnostic),
                };
                if let Some(existing) = chosen.get(&line)
                    && severity_rank(existing.severity) <= severity_rank(row.severity)
                {
                    return;
                }
                chosen.insert(line, row);
            };
            if let Some(items) =
                crate::store::inspection::linter::results().with(|state| state.items.clone())
            {
                for item in items.iter() {
                    consider(item);
                }
            }
            for item in crate::store::pane_diagnostics(split) {
                consider(&item);
            }

            chosen.into_values().collect()
        });
        let columns = computed(move || {
            let set = store::gutter::markers(split);
            let mut used = [false; SLOTS];
            used[SLOT_COLOR] = true;
            used[SLOT_TEST] = !set.tests.is_empty();
            used[SLOT_PREVIEW] = !set.previews.is_empty();
            for marker in set.navigation {
                used[nav_slot(marker.kind)] = true;
            }
            used[SLOT_LINT] = lints.with(|rows| !rows.is_empty());
            used[SLOT_BREAKPOINT] = has_breakpoints();
            used[SLOT_PLUGIN] = !crate::plugins::annotations::gutter_markers(split).is_empty();
            Columns(used)
        });
        Self {
            split,
            columns,
            lints,
        }
    }

    pub(super) fn width(self) -> f32 {
        ICON_COLUMN * self.columns.get().before(SLOTS) as f32
    }
}

pub(super) fn layer(layout: Layout, handle: Handle, viewport: Signal<Option<Viewport>>) -> View {
    let split = layout.split;
    let left = move |slot| {
        computed(move || {
            viewport.with(|v| {
                v.as_ref().map_or(px(0.), |view| {
                    slot_left(view, layout.columns.get().before(slot))
                })
            })
        })
    };
    let test_left = left(SLOT_TEST);
    let preview_left = left(SLOT_PREVIEW);
    let nav_left = left(SLOT_NAV);
    let cpp_left = left(SLOT_CPP);
    let lint_left = left(SLOT_LINT);
    let bp_left = left(SLOT_BREAKPOINT);
    let plugin_left = left(SLOT_PLUGIN);

    let plugin_markers = computed(move || {
        let items = crate::plugins::annotations::gutter_markers(split);
        let Some(view) = viewport.get() else {
            return Vec::new();
        };
        let Some(api) = handle.api::<EditorApi>() else {
            return Vec::new();
        };
        items
            .into_iter()
            .filter_map(|marker| {
                let top = visible_row(&api, &view, marker.line)?;
                Some(PluginRow { marker, top })
            })
            .collect::<Vec<_>>()
    });

    let tests = computed(move || {
        let set = store::gutter::markers(split);
        let Some(view) = viewport.get() else {
            return Vec::new();
        };
        let Some(api) = handle.api::<EditorApi>() else {
            return Vec::new();
        };
        let path = set.path;
        set.tests
            .into_iter()
            .filter_map(|marker| {
                let top = visible_row(&api, &view, marker.line)?;
                let status = store::testing::gutter_status_for(&path, &marker);
                Some(TestRow {
                    marker,
                    path: path.clone(),
                    top,
                    status,
                })
            })
            .collect::<Vec<_>>()
    });
    let previews = computed(move || {
        let set = store::gutter::markers(split);
        let Some(view) = viewport.get() else {
            return Vec::new();
        };
        let Some(api) = handle.api::<EditorApi>() else {
            return Vec::new();
        };
        let path = set.path;
        set.previews
            .into_iter()
            .filter_map(|marker| {
                let top = visible_row(&api, &view, marker.line)?;
                Some(PreviewRow {
                    marker,
                    path: path.clone(),
                    top,
                })
            })
            .collect::<Vec<_>>()
    });
    let navigation = computed(move || {
        let set = store::gutter::markers(split);
        let Some(view) = viewport.get() else {
            return Vec::new();
        };
        let Some(api) = handle.api::<EditorApi>() else {
            return Vec::new();
        };
        set.navigation
            .into_iter()
            .filter_map(|marker| {
                let top = visible_row(&api, &view, marker.line)?;
                Some(NavRow { marker, top })
            })
            .collect::<Vec<_>>()
    });
    let lints = computed(move || {
        let Some(view) = viewport.get() else {
            return Vec::new();
        };
        let Some(api) = handle.api::<EditorApi>() else {
            return Vec::new();
        };
        layout.lints.with(|rows| {
            rows.iter()
                .filter(|row| (view.first..=view.last).contains(&row.line))
                .cloned()
                .filter_map(|mut row| {
                    row.top = visible_row(&api, &view, row.line)?;
                    Some(row)
                })
                .collect::<Vec<_>>()
        })
    });
    let breakpoints = computed(move || {
        let Some(view) = viewport.get() else {
            return Vec::new();
        };
        let Some(api) = handle.api::<EditorApi>() else {
            return Vec::new();
        };
        let mut by_line: BTreeMap<u32, (SourceBreakpoint, BreakpointRuntimeStatus)> =
            BTreeMap::new();
        for (point, status) in store::pane_points_with_status(split) {
            if point.line == 0 {
                continue;
            }
            if let Some(existing) = by_line.get(&point.line)
                && breakpoint_priority(&existing.1) <= breakpoint_priority(&status)
            {
                continue;
            }
            by_line.insert(point.line, (point, status));
        }
        by_line
            .into_iter()
            .filter_map(|(line, (point, status))| {
                let top = visible_row(&api, &view, line.saturating_sub(1))?;
                Some(BreakpointRow {
                    line,
                    top,
                    point,
                    status,
                })
            })
            .collect::<Vec<_>>()
    });

    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::BoxNone)
        .child(each(
            move || tests.get(),
            |row| {
                (
                    row.marker.line,
                    row.marker.column,
                    row.marker.kind as u8,
                    row.marker.name.clone(),
                )
            },
            move |row, _| {
                let top = move || row.with(|r| r.top);
                let left = test_left;
                let marker = computed(move || row.with(|r| r.clone()));
                view()
                    .absolute()
                    .left(move || left.get())
                    .top(top)
                    .child(dynamic(move || {
                        let item = marker.get();
                        let item = item.clone();
                        test_icon(item, split, handle)
                    }))
            },
        ))
        .child(each(
            move || previews.get(),
            |row| {
                (
                    row.marker.line,
                    row.marker.kind as u8,
                    row.marker.component.clone(),
                    row.marker.title.clone(),
                )
            },
            move |row, _| {
                let top = move || row.with(|r| r.top);
                let left = preview_left;
                let marker = computed(move || row.with(|r| r.clone()));
                view()
                    .absolute()
                    .left(move || left.get())
                    .top(top)
                    .child(dynamic(move || preview_icon(marker.get(), split)))
            },
        ))
        .child(each(
            move || navigation.get(),
            |row| {
                (
                    row.marker.line,
                    row.marker.kind as u8,
                    row.marker.label.clone(),
                )
            },
            move |row, _| {
                let top = move || row.with(|r| r.top);
                let nav_left = nav_left;
                let cpp_left = cpp_left;
                let marker = computed(move || row.with(|r| r.clone()));
                view()
                    .absolute()
                    .left(move || {
                        let kind = marker.with(|r| r.marker.kind);
                        if nav_slot(kind) == SLOT_CPP {
                            cpp_left.get()
                        } else {
                            nav_left.get()
                        }
                    })
                    .top(top)
                    .child(dynamic(move || nav_icon(marker.get(), split, handle)))
            },
        ))
        .child(each(
            move || lints.get(),
            |row| (row.line, row.code.clone(), row.message.clone()),
            move |row, _| {
                let top = move || row.with(|r| r.top);
                let left = lint_left;
                let marker = computed(move || row.with(|r| r.clone()));
                view()
                    .absolute()
                    .left(move || left.get())
                    .top(top)
                    .child(dynamic(move || lint_icon(marker.get(), split)))
            },
        ))
        .child(each(
            move || breakpoints.get(),
            |row| row.line,
            move |row, _| {
                let top = move || row.with(|r| r.top);
                let left = bp_left;
                let marker = computed(move || row.with(|r| r.clone()));
                view()
                    .absolute()
                    .left(move || left.get())
                    .top(top)
                    .child(dynamic(move || {
                        breakpoint_icon(marker.get(), split, handle)
                    }))
            },
        ))
        .child(each(
            move || plugin_markers.get(),
            |row| {
                (
                    row.marker.line,
                    row.marker.owner.clone(),
                    row.marker.title.clone(),
                    row.marker.command.clone(),
                    row.marker.popover.is_some(),
                )
            },
            move |row, _| {
                let top = move || row.with(|r| r.top);
                let left = plugin_left;
                let marker = row.with_untracked(|r| r.marker.clone());
                view()
                    .absolute()
                    .left(move || left.get())
                    .top(top)
                    .child(plugin_icon(marker, split, handle))
            },
        ))
}

fn plugin_markdown_tooltip(markdown: String) -> nsh_base::TooltipElement {
    nsh_base::tooltip().child(
        view()
            .max_w(px(340.))
            .px_2()
            .py_1()
            .rounded(px(5.))
            .bg(|| theme().color("tooltip").unwrap_or_else(|| theme().popover))
            .border_1()
            .border_color(|| {
                theme()
                    .color("tooltip-border")
                    .unwrap_or_else(|| theme().border)
            })
            .shadow_md()
            .child(
                nsh_base::text_view::text_view()
                    .markdown(move || Some(SharedString::from(markdown.clone()))),
            ),
    )
}

fn plugin_icon_visual(marker: &PluginGutterMarker) -> AnyElement {
    let custom = marker.color;
    let tint = move || custom.unwrap_or_else(|| color(crate::theme::link()));
    if let Some(raw_svg) = marker.svg.clone() {
        let initial_hex = if marker.color_hex.is_empty() {
            tint().to_hex()
        } else {
            marker.color_hex.clone()
        };
        if crate::icons::svg::sanitize_svg(raw_svg.as_bytes(), Some(&initial_hex)).is_ok() {
            let color_override = (!marker.color_hex.is_empty()).then(|| marker.color_hex.clone());
            return svg(move || {
                let hex = color_override.clone().unwrap_or_else(|| tint().to_hex());
                crate::icons::svg::sanitize_svg(raw_svg.as_bytes(), Some(&hex))
                    .map(|s| ImageSrc::svg_markup(&s.markup))
                    .unwrap_or_else(|_| Lucide::Bookmark.source())
            })
            .w(px(12.))
            .h(px(12.))
            .into_element();
        }
    }
    let glyph = marker
        .icon
        .as_deref()
        .and_then(crate::plugins::plugin_icon)
        .unwrap_or(Lucide::Bookmark);
    lucide_icon(glyph, 12., tint).into_element()
}

fn plugin_icon(
    marker: PluginGutterMarker,
    split: crate::store::GroupId,
    handle: Handle,
) -> AnyElement {
    let label = if marker.title.trim().is_empty() {
        marker.owner.clone()
    } else {
        marker.title.clone()
    };
    let visual = plugin_icon_visual(&marker);
    let line1 = marker.line + 1;
    let mut base = view()
        .test_id(&format!("gutter-plugin-{line1}"))
        .role(AccessibilityRole::Button)
        .accessible(true)
        .focusable(
            marker.popover.is_some() || !marker.command.is_empty() || marker.navigate.is_some(),
        )
        .cursor_pointer()
        .size(px(ICON))
        .rounded(px(3.))
        .items_center()
        .justify_center()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .label(SharedString::from(label.clone()))
        .child(visual);

    if let Some(md) = marker.tooltip_markdown.clone() {
        base = base.tooltip(plugin_markdown_tooltip(md));
    } else {
        base = base.tooltip(hint_tooltip(SharedString::from(label)));
    }

    if let Some(popover_content) = marker.popover.clone() {
        let owner = Owner::current();
        let opened = signal(false);
        let plugin_owner = marker.owner.clone();
        let line = marker.line;
        return popup(Placement::Right)
            .open(move || Some(opened.get()))
            .on_open_change(move |e: &PopoverEvent| match e {
                PopoverEvent::OpenChange(true, _) => owner.run(|| opened.set(true)),
                PopoverEvent::OpenChange(false, OpenChangeReason::Cancel) => owner.run(|| {
                    opened.set(false);
                    if let Some(api) = handle.api::<EditorApi>() {
                        api.focus();
                    }
                }),
                PopoverEvent::OpenChange(false, _) => owner.run(|| opened.set(false)),
                _ => {}
            })
            .trigger(base)
            .child(when(
                move || opened.get(),
                move || render_gutter_popover(&plugin_owner, line, &popover_content),
            ))
            .into_element();
    }

    if !marker.command.is_empty() || marker.navigate.is_some() {
        let title = marker.title;
        let cmd = marker.command;
        let plugin_owner = marker.owner;
        let nav = marker.navigate;
        let line = marker.line;
        let col = marker.column;
        return base
            .on_press(move || {
                if !cmd.is_empty() {
                    invoke_gutter_command(split, &plugin_owner, &cmd, line, col, &title);
                } else if let Some(loc) = &nav {
                    navigate_gutter_location(split, loc);
                }
            })
            .into_element();
    }

    base.into_element()
}

#[test]
fn packed_columns_keep_distinct_targets_for_every_marker_combination() {
    for mask in 0..(1 << SLOTS) {
        let used = std::array::from_fn(|i| mask & (1 << i) != 0);
        let columns = Columns(used);
        let positions: Vec<_> = (0..SLOTS)
            .filter(|i| used[*i])
            .map(|i| columns.before(i))
            .collect();
        assert_eq!(positions, (0..columns.before(SLOTS)).collect::<Vec<_>>());
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        i18n::{LanguageOption, init_i18n},
        services::{app_services, set_app_services},
        store,
    };
    use nsh_core::prelude::*;
    use nsh_testing::Headless;
    use open_deveco_core::{AppServices, TestId, TestKind, TestResult, TestStatus, TestSuite};
    use std::sync::Arc;

    struct Restore(AppServices);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_app_services(self.0.clone());
        }
    }

    #[component]
    fn GutterScreen() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        init_i18n(LanguageOption::En);
        crate::plugins::initialize();
        store::seed_dirty_project_file("Math.test.ets");
        store::update_active_content(SharedString::from(
            "describe('Math', () => {\n  it('adds', 0, () => {});\n});\n",
        ));
        let suite = |case: Option<&str>| TestId {
            module: "entry".into(),
            kind: TestKind::LocalTest,
            suite: "Math".into(),
            case: case.map(str::to_owned),
            ..Default::default()
        };
        store::testing::tree().update(|t| {
            t.suites = vec![TestSuite {
                module: "entry".into(),
                kind: TestKind::LocalTest,
                file: "Math.test.ets".into(),
                name: "Math".into(),
                line: 1,
                parents: vec![],
                skipped: false,
                cases: vec![],
            }];
            t.results.insert(
                suite(Some("adds")),
                TestResult {
                    id: suite(Some("adds")),
                    status: TestStatus::Failed,
                    duration_ms: Some(4),
                    message: "boom".into(),
                    location: None,
                },
            );
        });
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button("Prepend", || {
                store::update_active_content(SharedString::from(
                    "// note\ndescribe('Math', () => {\n  it('adds', 0, () => {});\n});\n",
                ));
            }))
            .child(crate::editor::editor_pane())
    }

    #[test]
    fn dirty_test_gutter_icons_persist_shift_and_keep_last_status() -> Result<(), String> {
        let original = app_services();
        let _restore = Restore(original.clone());
        let mut services = original.clone();
        services.syntax = Arc::new(open_deveco_syntax::SyntaxManager::new(
            services.plugins.clone(),
        ));
        set_app_services(services);
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<GutterScreen>());
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:gutter-test-1")?;
        app.wait_for("id:gutter-test-2")?;
        let label = app
            .screen()
            .accessibility(Some("id:gutter-test-2"))?
            .and_then(|node| node.label)
            .unwrap_or_default();
        assert!(label.contains("Failed"), "{label}");
        app.press("id:gutter-test-2")?;
        app.wait_for("id:gutter-test-menu")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:gutter-test-menu", std::time::Duration::from_secs(1))?;
        app.press("Prepend")?;
        app.wait_for("id:gutter-test-3")?;
        let label = app
            .screen()
            .accessibility(Some("id:gutter-test-3"))?
            .and_then(|node| node.label)
            .unwrap_or_default();
        assert!(label.contains("Failed"), "{label}");
        Ok(())
    }
}
