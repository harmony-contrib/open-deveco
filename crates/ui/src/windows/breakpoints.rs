//! Run → View Breakpoints. Cancel discards the draft. Done, Escape and F4 save valid edits.
mod native;
mod policy;
mod symbolic;
use super::{tool_window, window_title_bar};
use crate::{
    controls::{
        icon_button, icon_menu_action, lucide_icon, primary_button, secondary_button,
        secondary_icon_button, text_field, with_context_menu,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store,
};
use nsh_base::{button, h_resizable, resizable_panel, theme};
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::{
    BreakpointRuntimeStatus, BreakpointTarget as Target, ExceptionBreakpoints as Exceptions,
    SourceBreakpoint as Point,
};
use policy::{Group, invalid_hits, source};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Default, Clone)]
struct Draft {
    open: bool,
    points: Vec<Point>,
    selected: Option<usize>,
    exceptions: Exceptions,
    original_mode: Exceptions,
    caught: bool,
    grouped: bool,
    collapsed: std::collections::BTreeSet<Group>,
    native: native::Exceptions,
    native_selected: bool,
    columns: BTreeMap<usize, String>,
    child: Option<symbolic::Entry>,
    hide_exceptions: bool,
}

fn draft() -> Signal<Draft> {
    crate::projects::local::<Draft>()
}
pub(crate) fn is_open() -> bool {
    draft().with(|s| s.open)
}
pub(crate) fn close() {
    draft().set(Draft::default());
}

fn start(point: Option<Point>, replace: bool) {
    let mut points = store::all_breakpoints();
    let selected = point.map(|p| {
        let index = points
            .iter()
            .position(|v| p.same_location(v))
            .unwrap_or_else(|| {
                points.push(p.clone());
                points.len() - 1
            });
        if replace {
            points[index] = p;
        }
        index
    });
    let exceptions = store::displayed_exceptions();
    draft().set(Draft {
        open: true,
        points,
        selected,
        exceptions,
        original_mode: exceptions,
        native: native::Exceptions::load(),
        caught: exceptions == Exceptions::All,
        grouped: true,
        ..Default::default()
    });
    if let Some(index) = selected {
        draft().update(|s| s.select(index));
    }
}
pub(crate) fn open() {
    start(None, false)
}
/// Open the dialog with unsaved inline edits injected for the matching point.
pub(crate) fn edit_draft(bp: Point) {
    start(Some(bp), true)
}
#[cfg(test)]
fn edit(bp: Point) {
    start(Some(bp), false)
}
fn invalid() -> bool {
    draft().with(|s| s.child.is_some() || s.first_error().is_some())
}
fn reveal_invalid() {
    draft().update(|s| {
        if let Some((index, _)) = s.first_error() {
            s.select(index);
        }
    });
}
fn done() -> bool {
    if !is_open() || symbolic::is_open() {
        return false;
    }
    if invalid() {
        reveal_invalid();
        return false;
    }
    let (points, mode, native) = draft().with_untracked(|s| {
        (
            s.points.clone(),
            (s.exceptions != s.original_mode).then_some(s.exceptions),
            s.native.changed_filters(),
        )
    });
    store::commit_breakpoints(points, mode, native);
    close();
    true
}

fn retry_selected(i: usize) {
    if !is_open() || symbolic::is_open() {
        return;
    }
    if invalid() {
        reveal_invalid();
        return;
    }
    let payload = draft().with_untracked(|s| {
        let target = s.points.get(i)?.clone();
        Some((
            s.points.clone(),
            (s.exceptions != s.original_mode).then_some(s.exceptions),
            s.native.changed_filters(),
            target,
        ))
    });
    if let Some((points, mode, native, target)) = payload {
        if let Some(m) = mode {
            draft().update(|s| s.original_mode = m);
        }
        store::retry_breakpoints_snapshot(points, mode, native, &target);
    }
}

fn runtime_accent(status: &BreakpointRuntimeStatus) -> AdaptiveColor {
    match status {
        BreakpointRuntimeStatus::Failed { .. } => theme().destructive,
        BreakpointRuntimeStatus::Unverified { .. } => crate::theme::warning(),
        BreakpointRuntimeStatus::Verified { .. } => crate::theme::success(),
        BreakpointRuntimeStatus::Pending => crate::theme::link(),
        BreakpointRuntimeStatus::Disabled | BreakpointRuntimeStatus::Idle => {
            theme().muted_foreground
        }
    }
}

fn runtime_badge_icon(status: &BreakpointRuntimeStatus) -> Lucide {
    match status {
        BreakpointRuntimeStatus::Failed { .. } => Lucide::CircleX,
        BreakpointRuntimeStatus::Unverified { .. } => Lucide::TriangleExclamationPoint,
        BreakpointRuntimeStatus::Verified { .. } => Lucide::CircleCheck,
        BreakpointRuntimeStatus::Pending => Lucide::Clock,
        BreakpointRuntimeStatus::Disabled => Lucide::CircleSlash,
        BreakpointRuntimeStatus::Idle => Lucide::CircleDot,
    }
}

pub(crate) fn toggle() {
    store::toggle_breakpoint_at_line(store::editor_cursor_pos().0.saturating_sub(1));
}
pub(crate) fn toggle_enabled() {
    let Some(point) = store::line_breakpoint(store::editor_cursor_pos().0.saturating_sub(1)) else {
        return;
    };
    let mut items = store::all_breakpoints();
    if let Some(p) = items.iter_mut().find(|p| p.same_location(&point)) {
        p.enabled = !p.enabled;
        store::update_breakpoints(items, None)
    }
}

fn add(column: bool) {
    let (line, col) = store::editor_cursor_pos();
    if let Some(current) = store::line_breakpoint(line.saturating_sub(1)) {
        let point = Point {
            file: current.file,
            line: current.line,
            column: column.then_some(col.max(1)),
            ..Default::default()
        };
        draft().update(|s| s.insert(point));
    }
}
fn remove() {
    draft().update(Draft::remove);
}

fn check(
    label: &'static str,
    get: impl Fn() -> bool + Copy + 'static,
    change: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    button()
        .accessibility_label(tr(label))
        .on_press(change)
        .selected(get)
        .flex_row()
        .items_center()
        .gap_1p5()
        .px_1p5()
        .py_1()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .disabled_style(|s| s.opacity(0.4))
        .child(lucide_icon(
            move || {
                if get() {
                    Lucide::SquareCheck
                } else {
                    Lucide::Square
                }
            },
            15.,
            move || {
                color(if get() {
                    theme().ring
                } else {
                    theme().muted_foreground
                })
            },
        ))
        .child(
            text(tr(label))
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
}

fn row() -> View {
    view().flex_row().items_center().gap_1p5().min_w(px(0.))
}
fn can_toggle_exceptions() -> bool {
    store::supports_exceptions(Exceptions::All) || store::supports_exceptions(Exceptions::Uncaught)
}
fn can_change_caught() -> bool {
    let mode = draft().with(|s| s.exceptions);
    store::supports_exceptions(if mode == Exceptions::All {
        Exceptions::Uncaught
    } else {
        Exceptions::All
    })
}

fn toggle_exceptions() {
    if !can_toggle_exceptions() {
        return;
    }
    let all = store::supports_exceptions(Exceptions::All);
    let uncaught = store::supports_exceptions(Exceptions::Uncaught);
    draft().update(|s| {
        s.exceptions = if s.exceptions != Exceptions::None {
            Exceptions::None
        } else if all && (s.caught || !uncaught) {
            Exceptions::All
        } else {
            Exceptions::Uncaught
        };
    });
}

fn group_row(
    name: SharedString,
    icon: Lucide,
    fold: (impl Fn() -> bool + Copy + 'static, impl Fn() + 'static),
    check_state: (impl Fn() -> bool + 'static, impl Fn() -> bool + 'static),
    toggle: impl Fn() + 'static,
    editable: fn() -> bool,
) -> impl IntoElement {
    let (collapsed, expand) = fold;
    let (enabled, active_tint) = check_state;
    let checked = computed(enabled);
    let active = computed(active_tint);
    row()
        .w_full()
        .h(px(23.))
        .pr_1()
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .child(
            button()
                .accessibility_label(crate::controls::disclosure_label(name.clone()))
                .w(px(18.))
                .h(px(18.))
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .cursor_pointer()
                .hover(|s| s.bg(|| theme().sidebar_accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .on_press(expand)
                .child(lucide_icon(
                    move || {
                        if collapsed() {
                            Lucide::ChevronRight
                        } else {
                            Lucide::ChevronDown
                        }
                    },
                    14.,
                    || color(theme().muted_foreground),
                )),
        )
        .child(
            button()
                .accessibility_label(tr("debugger.enabled"))
                .w(px(18.))
                .h(px(18.))
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .cursor_pointer()
                .hover(|s| s.bg(|| theme().sidebar_accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .disabled_style(|s| s.opacity(0.4))
                .selected(move || checked.get())
                .on_press(toggle)
                .disabled(move || !editable())
                .child(lucide_icon(
                    move || {
                        if checked.get() {
                            Lucide::SquareCheck
                        } else {
                            Lucide::Square
                        }
                    },
                    14.,
                    move || {
                        color(if checked.get() {
                            theme().ring
                        } else {
                            theme().muted_foreground
                        })
                    },
                )),
        )
        .child(lucide_icon(icon, 14., move || {
            color(if active.get() {
                theme().destructive
            } else {
                theme().muted_foreground
            })
        }))
        .child(
            text(name)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .text_color(|| theme().foreground)
                .min_w(px(0.))
                .truncate(),
        )
}

fn file_group(path: Group, name: String, collapsed: bool) -> impl IntoElement {
    let file = path.clone();
    let any_file = path.clone();
    let bulk = path.clone();
    group_row(
        name.into(),
        path.icon(),
        (
            move || collapsed,
            move || {
                draft().update(|s| {
                    if !s.collapsed.remove(&path) {
                        s.collapsed.insert(path.clone());
                    }
                })
            },
        ),
        (
            move || {
                draft().with(|s| {
                    s.points
                        .iter()
                        .filter(|p| Group::of(p) == file)
                        .all(|p| p.enabled)
                })
            },
            move || {
                draft().with(|s| {
                    s.points
                        .iter()
                        .any(|p| Group::of(p) == any_file && p.enabled)
                })
            },
        ),
        move || {
            draft().update(|s| {
                let enabled = s.points.iter().any(|p| Group::of(p) == bulk && !p.enabled);
                for p in s.points.iter_mut().filter(|p| Group::of(p) == bulk) {
                    p.enabled = enabled;
                }
            })
        },
        || true,
    )
}

fn jump_selected(project: Owner) {
    // A mouse press belongs to the child window. Closing that window retires
    // its event owner, so apply the draft and schedule the jump in the parent.
    project.run(|| {
        let target = draft().with_untracked(|s| s.selected.and_then(|i| s.points.get(i)).cloned());
        if let Some(p) = target
            && source(&p)
            && done()
        {
            crate::projects::after_render(move || {
                store::open_diagnostic_location(p.file, p.line, p.column.unwrap_or(1))
            });
        }
    });
}

pub(crate) fn source_preview_lines(
    content: &str,
    line1: u32,
    context: usize,
) -> Vec<(u32, String, bool)> {
    let idx = line1.saturating_sub(1) as usize;
    let start = idx.saturating_sub(context);
    content
        .lines()
        .enumerate()
        .skip(start)
        .take(idx - start + 1 + context)
        .map(|(i, line)| ((i + 1) as u32, line.to_owned(), i == idx))
        .collect()
}

// One cache per dialog. Switching the selected breakpoint must not cancel a
// read in progress or let a late result replace a different file's preview.
type Previews = BTreeMap<PathBuf, Option<Result<SharedString, String>>>;

fn preview_for_point(
    path: PathBuf,
    line1: u32,
    cache: Signal<Previews>,
    owner: Owner,
) -> impl IntoElement {
    let buffer = untracked(|| {
        store::open_tabs()
            .into_iter()
            .filter_map(store::plugin_file)
            .find(|entry| entry.full_path == path)
            .and_then(|entry| entry.content)
    });
    if buffer.is_none() && !cache.with_untracked(|c| c.contains_key(&path)) {
        cache.update(|c| {
            c.insert(path.clone(), None);
        });
        let project = crate::services::app_services().project;
        let file = path.clone();
        owner.run(|| {
            spawn(async move {
                let request = file.clone();
                let result = blocking(move || project.read_project_file(&request))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.map(SharedString::from).map_err(|e| e.to_string()));
                cache.update(|c| {
                    c.insert(file, Some(result));
                });
            });
        });
    }
    let source = computed(move || {
        buffer
            .clone()
            .map(Ok)
            .or_else(|| cache.with(|c| c.get(&path).cloned().flatten()))
    });
    dynamic(move || {
        let message = |label: SharedString, error: bool| {
            view()
                .w_full()
                .p_2()
                .rounded(px(4.))
                .border_1()
                .border_color(|| theme().border)
                .child(text(label).text_size(px(12.)).text_color(move || {
                    if error {
                        theme().destructive
                    } else {
                        theme().muted_foreground
                    }
                }))
        };
        let lines = match source.get() {
            Some(Ok(text)) => source_preview_lines(&text, line1, 1),
            Some(Err(err)) => return message(err.into(), true),
            None => return message(tr("debugger.preview_loading")(), false),
        };
        if lines.is_empty() {
            return message(tr("debugger.no_preview")(), false);
        }
        let mut box_view = view()
            .w_full()
            .flex_col()
            .p_1p5()
            .rounded(px(4.))
            .border_1()
            .border_color(|| theme().border)
            .bg(|| theme().background);
        for (num, code, is_target) in lines {
            box_view = box_view.child(
                row()
                    .w_full()
                    .h(px(19.))
                    .px_1()
                    .rounded(px(2.))
                    .style_when(
                        move || is_target,
                        |v| v.bg(|| theme().destructive.opacity(0.10)),
                    )
                    .child(
                        text(format!("{num:>4}"))
                            .w(px(36.))
                            .font_family("monospace")
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        view()
                            .w(px(9.))
                            .h(px(9.))
                            .rounded(px(5.))
                            .style_when(move || is_target, |v| v.bg(|| theme().destructive)),
                    )
                    .child(
                        text(code)
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_family("monospace")
                            .text_size(px(11.5))
                            .text_color(move || {
                                if is_target {
                                    theme().foreground
                                } else {
                                    theme().muted_foreground
                                }
                            }),
                    ),
            );
        }
        box_view
    })
}

fn list(project: Owner) -> impl IntoElement {
    let rows = computed(|| {
        draft().with(|s| {
            let mut points = s
                .points
                .iter()
                .enumerate()
                .map(|(i, p)| (i, Group::of(p), p.line, p.column, policy::caption(p, false)))
                .collect::<Vec<_>>();
            if s.grouped {
                points.sort_by_key(|(_, group, line, column, _)| (group.clone(), *line, *column))
            } else {
                points.sort_by_key(|(_, group, ..)| match group {
                    Group::File(_) => 0,
                    Group::Ark => 1,
                    Group::Cpp => 2,
                    Group::Instruction => 3,
                });
            }
            (points, s.grouped, s.collapsed.clone())
        })
    });
    view()
        .test_id("debugger-breakpoint-list")
        .size_full()
        .min_w(px(0.))
        .min_h(px(0.))
        .overflow_hidden()
        .pr_1p5()
        .flex_col()
        .gap_1()
        .child(
            row()
                .child(symbolic::add_menu())
                .child(
                    icon_button(Lucide::Minus, tr("debugger.remove"), || false, remove)
                        .test_id("debugger.remove")
                        .disabled(|| draft().with(|s| s.selected.is_none())),
                )
                .child(
                    icon_button(
                        Lucide::ListChecks,
                        tr("debugger.group"),
                        || draft().with(|s| s.grouped),
                        || draft().update(|s| s.grouped = !s.grouped),
                    )
                    .test_id("debugger.group"),
                )
                .child(symbolic::other_menu()),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
                .rounded(px(4.))
                .bg(|| theme().background)
                .border_1()
                .border_color(|| theme().border)
                .child(
                    view()
                        .flex_col()
                        .w_full()
                        .p_1()
                        .child(group_row(
                            tr("breakpoint_policy.ark_exceptions")(),
                            Lucide::Zap,
                            (
                                || draft().with(|s| s.hide_exceptions),
                                || draft().update(|s| s.hide_exceptions = !s.hide_exceptions),
                            ),
                            (
                                || draft().with(|s| s.exceptions != Exceptions::None),
                                || draft().with(|s| s.exceptions != Exceptions::None),
                            ),
                            toggle_exceptions,
                            can_toggle_exceptions,
                        ))
                        .child(when(
                            || draft().with(|s| !s.hide_exceptions),
                            || {
                                let selected =
                                    || draft().with(|s| s.selected.is_none() && !s.native_selected);
                                let enabled = || draft().with(|s| s.exceptions != Exceptions::None);
                                row()
                                    .pl(px(36.))
                                    .pr_1()
                                    .rounded(px(4.))
                                    .bg(move || crate::controls::item_background(selected(), false))
                                    .hover(move |s| {
                                        s.bg(move || {
                                            crate::controls::item_background(selected(), true)
                                        })
                                    })
                                    .child(
                                        button()
                                            .accessibility_label(tr("debugger.enabled"))
                                            .w(px(18.))
                                            .h(px(18.))
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(3.))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(|| theme().accent))
                                            .focus_visible(|s| {
                                                s.outline(px(2.)).outline_color(|| theme().ring)
                                            })
                                            .disabled_style(|s| s.opacity(0.4))
                                            .selected(enabled)
                                            .on_press(toggle_exceptions)
                                            .disabled(|| !can_toggle_exceptions())
                                            .child(lucide_icon(
                                                move || {
                                                    if enabled() {
                                                        Lucide::SquareCheck
                                                    } else {
                                                        Lucide::Square
                                                    }
                                                },
                                                15.,
                                                move || {
                                                    color(if enabled() {
                                                        theme().ring
                                                    } else {
                                                        theme().muted_foreground
                                                    })
                                                },
                                            )),
                                    )
                                    .child(lucide_icon(Lucide::Zap, 14., move || {
                                        color(if enabled() {
                                            theme().destructive
                                        } else {
                                            theme().muted_foreground
                                        })
                                    }))
                                    .child(
                                        button()
                                            .test_id("debugger.exceptions_row")
                                            .selected(selected)
                                            .min_w(px(0.))
                                            .flex_1()
                                            .h(px(24.))
                                            .px_1()
                                            .flex_row()
                                            .items_center()
                                            .cursor_pointer()
                                            .focus_visible(|s| {
                                                s.outline(px(2.)).outline_color(|| theme().ring)
                                            })
                                            .on_press(|| {
                                                draft().update(|s| {
                                                    s.selected = None;
                                                    s.native_selected = false;
                                                })
                                            })
                                            .child(
                                                text(tr("debugger.on_exception"))
                                                    .min_w(px(0.))
                                                    .truncate()
                                                    .text_size(px(13.))
                                                    .text_color(move || {
                                                        if selected() {
                                                            theme().sidebar_primary_foreground
                                                        } else if enabled() {
                                                            theme().foreground
                                                        } else {
                                                            theme().muted_foreground
                                                        }
                                                    }),
                                            ),
                                    )
                            },
                        ))
                        .child(native::group())
                        .child(dynamic(move || {
                            let (items, grouped, collapsed) = rows.get();
                            let mut list = view().flex_col().w_full();
                            let mut last = None;
                            for (i, path, _, _, name) in items {
                                let icon = path.icon();
                                if grouped || !matches!(path, Group::File(_)) {
                                    let hidden = collapsed.contains(&path);
                                    if last.as_ref() != Some(&path) {
                                        list = list.child(file_group(
                                            path.clone(),
                                            path.label(),
                                            hidden,
                                        ));
                                        last = Some(path.clone());
                                    }
                                    if hidden {
                                        continue;
                                    }
                                }
                                let select = move || draft().update(|s| s.select(i));
                                let last_click = std::cell::Cell::new(None::<std::time::Instant>);
                                let enabled = move || {
                                    draft().with(|s| s.points.get(i).is_some_and(|p| p.enabled))
                                };
                                let selected_row = move || draft().with(|s| s.selected == Some(i));
                                let missing_row = move || {
                                    draft()
                                        .with(|s| s.points.get(i).is_some_and(policy::missing_file))
                                };
                                let runtime_status = move || {
                                    draft()
                                        .with(|s| {
                                            s.points
                                                .get(i)
                                                .map(store::breakpoint_runtime_status)
                                                .unwrap_or_default()
                                        })
                                };
                                let row_tooltip = move || {
                                    draft().with(|s| {
                                        let Some(p) = s.points.get(i) else {
                                            return SharedString::default();
                                        };
                                        let base = policy::caption(p, true);
                                        let st = store::breakpoint_runtime_status(p);
                                        let Some(label) = store::breakpoint_status_label(&st)
                                        else {
                                            return SharedString::from(base);
                                        };
                                        let header = format!("{base} · {label}");
                                        match store::breakpoint_status_detail(&st) {
                                            Some(detail) if !detail.is_empty() => {
                                                SharedString::from(format!("{header}\n{detail}"))
                                            }
                                            _ => SharedString::from(header),
                                        }
                                    })
                                };
                                let toggle = move || {
                                    draft().update(|s| {
                                        if let Some(p) = s.points.get_mut(i) {
                                            p.enabled = !p.enabled;
                                        }
                                    })
                                };
                                let item = row()
                                    .pl(px(36.))
                                    .pr_1()
                                    .rounded(px(4.))
                                    .bg(move || {
                                        crate::controls::item_background(selected_row(), false)
                                    })
                                    .hover(move |s| {
                                        s.bg(move || {
                                            crate::controls::item_background(selected_row(), true)
                                        })
                                    })
                                    .child(
                                        button()
                                            .accessibility_label(tr("debugger.enabled"))
                                            .w(px(18.))
                                            .h(px(18.))
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(3.))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(|| theme().accent))
                                            .focus_visible(|s| {
                                                s.outline(px(2.)).outline_color(|| theme().ring)
                                            })
                                            .on_press(toggle)
                                            .selected(enabled)
                                            .child(lucide_icon(
                                                move || {
                                                    if enabled() {
                                                        Lucide::SquareCheck
                                                    } else {
                                                        Lucide::Square
                                                    }
                                                },
                                                15.,
                                                move || {
                                                    color(if enabled() {
                                                        theme().ring
                                                    } else {
                                                        theme().muted_foreground
                                                    })
                                                },
                                            )),
                                    )
                                    .child(
                                        button()
                                            .test_id(&format!("debugger.point-{i}"))
                                            .selected(selected_row)
                                            .accessibility_label(row_tooltip)
                                            .tooltip(crate::controls::hint_tooltip(row_tooltip))
                                            .min_w(px(0.))
                                            .flex_1()
                                            .h(px(24.))
                                            .px_1()
                                            .cursor_pointer()
                                            .focus_visible(|s| {
                                                s.outline(px(2.)).outline_color(|| theme().ring)
                                            })
                                            .on_press(move || {
                                                let same_row = draft()
                                                    .with_untracked(|s| s.selected == Some(i));
                                                select();
                                                let now = std::time::Instant::now();
                                                if same_row
                                                    && last_click.get().is_some_and(|t| {
                                                        now.duration_since(t)
                                                            < std::time::Duration::from_millis(450)
                                                    })
                                                {
                                                    last_click.set(None);
                                                    policy::navigate(i, project);
                                                } else {
                                                    last_click.set(Some(now));
                                                }
                                            })
                                            .flex_row()
                                            .items_center()
                                            .gap_1p5()
                                            .child(lucide_icon(
                                                move || {
                                                    if missing_row() {
                                                        Lucide::TriangleExclamationPoint
                                                    } else {
                                                        let st = runtime_status();
                                                        match st {
                                                            BreakpointRuntimeStatus::Failed { .. }
                                                            | BreakpointRuntimeStatus::Unverified { .. }
                                                            | BreakpointRuntimeStatus::Pending => {
                                                                runtime_badge_icon(&st)
                                                            }
                                                            _ => icon,
                                                        }
                                                    }
                                                },
                                                13.,
                                                move || {
                                                    color(if missing_row() {
                                                        crate::theme::warning()
                                                    } else {
                                                        let st = runtime_status();
                                                        match st {
                                                            BreakpointRuntimeStatus::Failed { .. }
                                                            | BreakpointRuntimeStatus::Unverified { .. }
                                                            | BreakpointRuntimeStatus::Pending => {
                                                                runtime_accent(&st)
                                                            }
                                                            BreakpointRuntimeStatus::Disabled => {
                                                                theme().muted_foreground
                                                            }
                                                            BreakpointRuntimeStatus::Verified {
                                                                ..
                                                            }
                                                            | BreakpointRuntimeStatus::Idle => {
                                                                if enabled() {
                                                                    theme().destructive
                                                                } else {
                                                                    theme().muted_foreground
                                                                }
                                                            }
                                                        }
                                                    })
                                                },
                                            ))
                                            .child(
                                                text(name)
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .text_color(move || {
                                                        if draft().with(|s| s.error(i).is_some()) {
                                                            theme().destructive
                                                        } else if missing_row() {
                                                            crate::theme::warning()
                                                        } else if selected_row() {
                                                            theme().sidebar_primary_foreground
                                                        } else if !enabled() {
                                                            theme().muted_foreground
                                                        } else {
                                                            theme().foreground
                                                        }
                                                    })
                                                    .truncate()
                                                    .text_size(px(13.)),
                                            )
                                            .child(when(
                                                move || {
                                                    !matches!(
                                                        runtime_status(),
                                                        BreakpointRuntimeStatus::Idle
                                                            | BreakpointRuntimeStatus::Disabled
                                                    )
                                                },
                                                move || {
                                                    text(move || {
                                                        let st = runtime_status();
                                                        store::breakpoint_status_label(&st)
                                                            .unwrap_or_default()
                                                    })
                                                    .test_id(&format!("debugger.point-status-{i}"))
                                                    .text_size(px(11.))
                                                    .text_color(move || {
                                                        if selected_row() {
                                                            theme().sidebar_primary_foreground
                                                        } else {
                                                            let st = runtime_status();
                                                            match st {
                                                                BreakpointRuntimeStatus::Verified {
                                                                    ..
                                                                } => crate::theme::success(),
                                                                _ => runtime_accent(&st),
                                                            }
                                                        }
                                                    })
                                                },
                                            )),
                                    );
                                list = list.child(with_context_menu(
                                    item,
                                    [
                                        icon_menu_action(
                                            Some(Lucide::Pencil),
                                            tr("debugger.edit"),
                                            None,
                                            move || {
                                                select();
                                                symbolic::edit(i)
                                            },
                                        )
                                        .into_element(),
                                        icon_menu_action(
                                            Some(Lucide::CircleDot),
                                            tr("debugger.toggle"),
                                            None,
                                            toggle,
                                        )
                                        .into_element(),
                                    ],
                                ));
                            }
                            list
                        })),
                ),
        )
}

fn field(label: &'static str, access: fn(&mut Point) -> &mut Option<String>) -> impl IntoElement {
    row()
        .w_full()
        .child(text(tr(label)).w(px(135.)).text_size(px(13.)))
        .child(
            text_field()
                .test_id(label)
                .label(tr(label))
                .placeholder(if label == "debugger.hits" {
                    "5, >=5, %3"
                } else {
                    ""
                })
                .min_w(px(0.))
                .flex_1()
                .hover(|s| s.border_color(|| theme().ring.opacity(0.65)))
                .style_when(
                    move || {
                        label == "debugger.hits"
                            && draft().with(|s| {
                                s.selected
                                    .and_then(|i| s.points.get(i))
                                    .is_some_and(invalid_hits)
                            })
                    },
                    |s| s.border_color(|| theme().destructive),
                )
                .value(move || {
                    draft().with(|s| {
                        s.selected
                            .and_then(|i| s.points.get(i))
                            .cloned()
                            .and_then(|mut p| access(&mut p).take())
                            .unwrap_or_default()
                    })
                })
                .on_change(move |v: &str| {
                    draft().update(|s| {
                        if let Some(point) = s.selected.and_then(|i| s.points.get_mut(i)) {
                            *access(point) = (!v.trim().is_empty()).then(|| v.to_owned());
                        }
                    })
                }),
        )
}

fn options(project: Owner) -> impl IntoElement {
    let owner = Owner::current();
    let previews = signal(Previews::new());
    // Keep the option controls mounted while editing hits, conditions or columns.
    let selected = computed(|| {
        draft().with(|s| {
            (
                s.native_selected,
                s.selected.and_then(|i| {
                    s.points
                        .get(i)
                        .map(|p| (i, p.file.clone(), p.line, p.target.clone()))
                }),
            )
        })
    });
    dynamic(move || {
        let mut body = view().w_full().min_w(px(0.)).flex_col().gap_2();
        let (native, selection) = selected.get();
        if let Some((i, path, line, target)) = selection {
            let is_source = matches!(target, Target::Source);
            body = body
                .child(
                    row()
                        .w_full()
                        .child(
                            text(move || {
                                draft().with(|s| {
                                    s.points
                                        .get(i)
                                        .map(|p| policy::caption(p, true))
                                        .unwrap_or_default()
                                })
                            })
                            .flex_1()
                            .min_w(px(0.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .text_size(px(14.)),
                        )
                        .child(when(
                            move || !is_source,
                            move || {
                                secondary_button(tr("debugger.edit"), move || symbolic::edit(i))
                                    .test_id("breakpoint_policy.edit")
                            },
                        )),
                )
                .child(
                    check(
                        "debugger.enabled",
                        move || draft().with(|s| s.points.get(i).is_some_and(|p| p.enabled)),
                        move || {
                            draft().update(|s| {
                                if let Some(p) = s.points.get_mut(i) {
                                    p.enabled = !p.enabled;
                                }
                            })
                        },
                    )
                    .test_id("debugger.point_enabled"),
                );
            let runtime_status = move || {
                draft().with(|s| {
                    s.points
                        .get(i)
                        .map(store::breakpoint_runtime_status)
                        .unwrap_or_default()
                })
            };
            body = body
                .child(when(
                    move || !matches!(runtime_status(), BreakpointRuntimeStatus::Idle),
                    move || {
                        let missing_source = move || {
                            draft().with(|s| s.points.get(i).is_some_and(policy::missing_file))
                        };
                        view()
                            .test_id("debugger.runtime_status")
                            .w_full()
                            .px_2()
                            .py_1()
                            .flex_col()
                            .gap_0p5()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(move || runtime_accent(&runtime_status()).opacity(0.45))
                            .bg(move || runtime_accent(&runtime_status()).opacity(0.10))
                            .child(
                                row()
                                    .w_full()
                                    .justify_between()
                                    .child(
                                        row()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .child(lucide_icon(
                                                move || runtime_badge_icon(&runtime_status()),
                                                14.,
                                                move || color(runtime_accent(&runtime_status())),
                                            ))
                                            .child(
                                                text(move || {
                                                    store::breakpoint_status_label(
                                                        &runtime_status(),
                                                    )
                                                    .unwrap_or_default()
                                                })
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(|| theme().foreground),
                                            ),
                                    )
                                    .child(
                                        row()
                                            .child(when(
                                                move || {
                                                    is_source
                                                        && !missing_source()
                                                        && matches!(
                                                            runtime_status(),
                                                            BreakpointRuntimeStatus::Unverified {
                                                                ..
                                                            } | BreakpointRuntimeStatus::Failed {
                                                                ..
                                                            }
                                                        )
                                                },
                                                move || {
                                                    secondary_button(tr("debugger.locate"), move || {
                                                        jump_selected(project)
                                                    })
                                                    .test_id("debugger.locate_breakpoint")
                                                },
                                            ))
                                            .child(when(
                                                move || {
                                                    matches!(
                                                        runtime_status(),
                                                        BreakpointRuntimeStatus::Unverified { .. }
                                                            | BreakpointRuntimeStatus::Failed { .. }
                                                    )
                                                },
                                                move || {
                                                    secondary_button(tr("debugger.retry"), move || {
                                                        retry_selected(i)
                                                    })
                                                    .test_id("debugger.retry_breakpoint")
                                                    .disabled(invalid)
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                text(move || {
                                    store::breakpoint_status_detail(&runtime_status())
                                        .unwrap_or_default()
                                })
                                .test_id("debugger.runtime_reason")
                                .text_size(px(12.))
                                .text_color(|| theme().muted_foreground),
                            )
                    },
                ))
                .child(policy::controls(i, is_source))
                .child(field("debugger.condition", |p| &mut p.condition))
                .child(field("debugger.hits", |p| &mut p.hit_condition))
                .child(when(
                    move || draft().with(|s| s.points.get(i).is_some_and(invalid_hits)),
                    || {
                        text(tr("debugger.invalid"))
                            .test_id("debugger.invalid_hits")
                            .text_color(|| theme().destructive)
                    },
                ))
                .child(field("debugger.log", |p| &mut p.log_message))
                .child(
                    text(tr("breakpoint_policy.log_hint"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(policy::dependency(i))
                .child(when(
                    move || {
                        draft().with(|s| s.error(i).is_some_and(|key| key != "debugger.invalid"))
                    },
                    move || {
                        text(move || {
                            draft().with(|s| {
                                s.error(i)
                                    .map_or_else(SharedString::default, |key| tr(key)())
                            })
                        })
                        .test_id("breakpoint_policy.invalid")
                        .text_color(|| theme().destructive)
                        .text_size(px(12.))
                    },
                ));
            if is_source {
                let missing_source =
                    move || draft().with(|s| s.points.get(i).is_some_and(policy::missing_file));
                body = body
                    .child(when(missing_source, || {
                        row()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(|| crate::theme::warning().opacity(0.45))
                            .bg(|| crate::theme::warning().opacity(0.10))
                            .justify_between()
                            .child(
                                row()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(lucide_icon(
                                        Lucide::TriangleExclamationPoint,
                                        14.,
                                        || color(crate::theme::warning()),
                                    ))
                                    .child(
                                        text(tr("debugger.missing_file"))
                                            .text_size(px(12.))
                                            .text_color(crate::theme::warning)
                                            .min_w(px(0.))
                                            .truncate(),
                                    ),
                            )
                            .child(
                                secondary_button(tr("debugger.remove"), remove)
                                    .test_id("debugger.remove_missing"),
                            )
                            .test_id("debugger.missing_file_banner")
                    }))
                    .child(
                        view()
                            .flex_col()
                            .gap_1()
                            .pt_2()
                            .border_t_1()
                            .border_color(|| theme().border)
                            .child(
                                row()
                                    .justify_between()
                                    .child(
                                        text(tr("debugger.source_preview"))
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(|| theme().muted_foreground),
                                    )
                                    .child(
                                        secondary_icon_button(
                                            Lucide::ExternalLink,
                                            tr("debugger.jump_to_source"),
                                            move || jump_selected(project),
                                        )
                                        .test_id("debugger.jump_to_source")
                                        .disabled(missing_source),
                                    ),
                            )
                            .child(preview_for_point(path, line, previews, owner)),
                    );
            }
        } else if native {
            body = body.child(native::options());
        } else {
            body = body
                .child(
                    text(tr("debugger.on_exception"))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.)),
                )
                .child(
                    check(
                        "debugger.enabled",
                        || draft().with(|s| s.exceptions != Exceptions::None),
                        toggle_exceptions,
                    )
                    .test_id("debugger.exception_toggle")
                    .disabled(|| !can_toggle_exceptions()),
                )
                .child(text(tr("debugger.suspend")).text_size(px(13.)))
                .child(
                    check(
                        "debugger.uncaught",
                        || draft().with(|s| s.exceptions != Exceptions::None),
                        toggle_exceptions,
                    )
                    .disabled(|| !can_toggle_exceptions()),
                )
                .child(
                    check(
                        "debugger.caught",
                        || draft().with(|s| s.exceptions == Exceptions::All),
                        || {
                            draft().update(|s| {
                                s.caught = s.exceptions != Exceptions::All;
                                s.exceptions = if s.caught {
                                    Exceptions::All
                                } else {
                                    Exceptions::Uncaught
                                };
                            })
                        },
                    )
                    .test_id("debugger.exception_caught")
                    .disabled(|| !can_change_caught()),
                )
                .child(when(
                    || {
                        !store::supports_exceptions(Exceptions::All)
                            || !store::supports_exceptions(Exceptions::Uncaught)
                    },
                    || {
                        text(|| {
                            let key = if !can_toggle_exceptions() {
                                "debug_capabilities.no_exceptions"
                            } else if store::supports_exceptions(Exceptions::All) {
                                "debug_capabilities.all_only"
                            } else {
                                "debug_capabilities.uncaught_only"
                            };
                            tr(key)()
                        })
                        .test_id("debugger.exception_hint")
                        .w_full()
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground)
                    },
                ));
        }
        body
    })
}

pub(crate) fn window() -> impl IntoElement {
    let project = Owner::current();
    tool_window(
        "breakpoints",
        WindowKind::Dialog,
        (948., 520.),
        tr_string("debugger.title"),
        is_open,
        |show| {
            if !show {
                close()
            }
        },
        move || {
            let apply = move || {
                project.run(done);
            };
            crate::modals::dismiss_on_escape(move || {
                if symbolic::is_open() {
                    symbolic::cancel()
                } else {
                    apply()
                }
            });
            nsh_core::element::on_key_with(
                "f4",
                nsh_core::element::KeyOptions {
                    when: nsh_core::keymap::When::Always,
                    ..Default::default()
                },
                move |_| jump_selected(project),
            );
            view()
                .size_full()
                .min_h(px(0.))
                .flex_col()
                .overflow_hidden()
                .child(
                    super::modal_background(symbolic::is_open)
                        .flex_col()
                        .overflow_hidden()
                        .bg(|| theme().sidebar)
                        .text_color(|| theme().foreground)
                        .child(window_title_bar(
                            Lucide::CircleDot,
                            tr("debugger.title"),
                            None,
                        ))
                        .child(
                            view()
                                .w_full()
                                .flex_1()
                                .min_h(px(0.))
                                .overflow_hidden()
                                .px_3()
                                .pt_2()
                                .child(
                                    h_resizable()
                                        .w_full()
                                        .h_full()
                                        .min_h(px(0.))
                                        .handle_class(
                                            "bg-border group-hover:bg-primary group-active:bg-primary",
                                        )
                                    .child(
                                        resizable_panel()
                                            .size(Some(px(288.)))
                                            .min_size(px(156.))
                                            .child(list(project)),
                                    )
                                    .child(
                                        resizable_panel().min_size(px(268.)).child(
                                            view()
                                                .size_full()
                                                .min_h(px(0.))
                                                .min_w(px(0.))
                                                .flex_col()
                                                .overflow_hidden()
                                                .child(
                                                    scroll()
                                                        .flex_1()
                                                        .min_h(px(0.))
                                                        .min_w(px(0.))
                                                        .w_full()
                                                        .child(
                                                            view()
                                                                .w_full()
                                                                .min_w(px(0.))
                                                                .flex_col()
                                                                .flex_shrink_0()
                                                                .pl_1p5()
                                                                .py_1()
                                                                .child(options(project)),
                                                        ),
                                                ),
                                        ),
                                    ),
                            ),
                        )
                        .child(
                            row()
                                .flex_none()
                                .w_full()
                                .p_3()
                                .gap_2()
                                .justify_end()
                                .border_t_1()
                                .border_color(|| theme().border)
                                .child(when(
                                    || {
                                        draft().with(|s| {
                                            s.first_error()
                                                .is_some_and(|(index, _)| s.selected != Some(index))
                                        })
                                    },
                                    || {
                                        button()
                                            .test_id("debugger.show_invalid")
                                            .min_w(px(0.))
                                            .flex_1()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(|| theme().accent))
                                            .on_press(reveal_invalid)
                                            .focus_visible(|s| {
                                                s.outline(px(2.)).outline_color(|| theme().ring)
                                            })
                                            .child(
                                                text(|| {
                                                    draft().with(|s| {
                                                        s.first_error()
                                                            .map(|(index, key)| {
                                                                format!(
                                                                    "{} · {}",
                                                                    policy::caption(
                                                                        &s.points[index],
                                                                        false
                                                                    ),
                                                                    tr(key)()
                                                                )
                                                            })
                                                            .unwrap_or_default()
                                                    })
                                                })
                                                .truncate()
                                                .text_color(|| theme().destructive)
                                                .text_size(px(12.)),
                                            )
                                    },
                                ))
                                .child(
                                    secondary_button(tr("debugger.cancel"), move || {
                                        project.run(close)
                                    })
                                    .test_id("debugger.cancel"),
                                )
                                .child(
                                    primary_button(tr("debugger.done"), apply)
                                        .test_id("debugger.done")
                                        .disabled(invalid),
                                ),
                        ),
                )
                .child(symbolic::windows())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::path::Path;
    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::ZhCn);
        view()
            .child(primary_button(tr("debugger.edit"), || {
                edit(Point {
                    file: "Index.ets".into(),
                    line: 8,
                    ..Default::default()
                })
            }))
            .child(primary_button(tr("debugger.view"), open))
            .child(text(|| -> SharedString {
                store::all_breakpoints()
                    .first()
                    .and_then(|p| p.condition.clone())
                    .unwrap_or_default()
                    .into()
            }))
            .child(text(|| format!("{:?}", store::exceptions())))
            .child(window())
    }
    #[test]
    fn edit_validate_and_reopen_breakpoints() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(px(1100.), px(740.));
        let mut app = Headless::start(config).unwrap();
        app.wait_for("编辑断点…")?;
        app.press("编辑断点…")?;
        app.wait_for("id:debugger.condition")?;
        app.type_text("id:debugger.condition", "count > 5")?;
        let list_width = |app: &Headless| -> Result<Points, String> {
            Ok(app
                .screen()
                .layout("id:debugger-breakpoint-list")?
                .unwrap()
                .bounds
                .size
                .width)
        };
        let before = list_width(&app)?;
        app.drag(
            "role:adjustable",
            nsh_core::geometry::point(px(40.), px(0.)),
            Default::default(),
        )?;
        assert!(list_width(&app)? > before);
        app.type_text("id:debugger.hits", "0")?;
        app.wait_for("命中次数应为正整数。")?;
        app.type_text("id:debugger.hits", "2")?;
        app.press("id:debugger.done")?;
        app.wait_for("count > 5")?;
        app.press("查看断点…")?;
        app.wait_for("未捕获的异常")?;
        app.press("未捕获的异常")?;
        app.press("id:debugger.done")?;
        app.wait_for("Uncaught")?;
        app.press("查看断点…")?;
        app.wait_for("同时在已捕获的异常处暂停")?;
        app.press("同时在已捕获的异常处暂停")?;
        app.press("id:debugger.done")?;
        app.wait_for("All")?;
        Ok(())
    }

    #[component]
    fn Symbolic() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        view()
            .child(primary_button("Edit", || {
                edit(Point {
                    target: Target::ArkSymbol {
                        method: "Foo.bar".into(),
                    },
                    line: 0,
                    ..Default::default()
                })
            }))
            .child(text(|| format!("Saved {}", store::all_breakpoints().len())))
            .child(window())
    }

    #[test]
    fn nested_cancel_keeps_the_outer_breakpoint_draft() -> Result<(), String> {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Symbolic>());
        config.viewport = Size::new(px(1100.), px(740.));
        let mut app = Headless::start(config).unwrap();
        let gone = std::time::Duration::from_secs(1);
        app.wait_for("Edit")?;
        app.press("Edit")?;
        app.wait_for("id:breakpoint_policy.edit")?;
        app.press("id:breakpoint_policy.add")?;
        app.wait_for("id:breakpoint_policy.cpp")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("id:breakpoint_policy.symbol")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:breakpoint_policy.symbol", gone)?;
        app.press("id:breakpoint_policy.add")?;
        app.wait_for("id:breakpoint_policy.ark")?;
        app.press_key("enter")?;
        app.wait_for("id:breakpoint_policy.method")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:breakpoint_policy.method", gone)?;
        app.press("id:breakpoint_policy.once")?;
        app.press("id:breakpoint_policy.edit")?;
        app.wait_for("id:breakpoint_policy.method")?;
        app.type_text("id:breakpoint_policy.method", "other")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:breakpoint_policy.method", gone)?;
        app.wait_for("id:debugger.done")?;
        app.press("id:breakpoint_policy.edit")?;
        app.wait_for("id:breakpoint_policy.method")?;
        assert_eq!(
            app.screen().input_text("id:breakpoint_policy.method")?,
            Some("Foo.bar")
        );
        app.press("id:breakpoint_policy.cancel")?;
        app.wait_for_gone("id:breakpoint_policy.method", gone)?;
        app.press("id:breakpoint_policy.native_row")?;
        app.wait_for("id:breakpoint_policy.native_enabled")?;
        app.press("id:breakpoint_policy.native_enabled")?;
        app.press("id:breakpoint_policy.catch")?;
        app.press("id:debugger.cancel")?;
        app.wait_for_gone("id:debugger.done", gone)?;
        app.wait_for("Saved 0")?;
        Ok(())
    }

    #[test]
    fn source_preview_centers_and_marks_breakpoint_line() {
        let content = "l1\nl2\nl3\nl4\nl5\nl6\nl7\n";
        let preview = source_preview_lines(content, 4, 2);
        assert_eq!(preview.len(), 5);
        assert_eq!(preview[0], (2, "l2".into(), false));
        assert_eq!(preview[2], (4, "l4".into(), true));
        assert_eq!(preview[4], (6, "l6".into(), false));
        let edge = source_preview_lines(content, 1, 2);
        assert_eq!(edge[0], (1, "l1".into(), true));
    }

    #[component]
    fn Multiple() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor();
        store::update_active_content("first\nunsaved source\nthird".into());
        store::select_file(1);
        let point = Point {
            file: "active.ets".into(),
            line: 2,
            ..Default::default()
        };
        store::update_breakpoints(
            vec![
                point.clone(),
                Point {
                    file: "inactive.rs".into(),
                    line: 1,
                    ..Default::default()
                },
                Point {
                    file: "active.ets".into(),
                    line: 3,
                    ..Default::default()
                },
            ],
            None,
        );
        view()
            .child(primary_button("Edit", move || edit(point.clone())))
            .child(text(|| {
                format!(
                    "Editor {} at {}",
                    store::active_file_index().unwrap(),
                    store::editor_cursor_pos().0
                )
            }))
            .child(window())
    }
    #[test]
    fn validation_follows_its_row_cancel_discards_and_jump_uses_unsaved_tab() -> Result<(), String>
    {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Multiple>());
        cfg.viewport = Size::new(px(1100.), px(740.));
        let mut ui = Headless::start(cfg).unwrap();
        let gone = std::time::Duration::from_secs(1);
        ui.wait_for("Edit")?;
        ui.press("Edit")?;
        ui.wait_for("unsaved source")?;
        ui.type_text("id:debugger.hits", "0")?;
        ui.wait_for("id:debugger.invalid_hits")?;
        assert!(!ui.screen().enabled("id:debugger.done")?);
        ui.press("id:debugger.point-1")?;
        ui.wait_for_gone("id:debugger.invalid_hits", gone)?;
        ui.wait_for("id:debugger.show_invalid")?;
        ui.press("id:debugger.exceptions_row")?;
        ui.wait_for("id:debugger.exception_toggle")?;
        ui.press_key("escape")?;
        ui.wait_for("id:debugger.invalid_hits")?;
        ui.press("id:debugger.point-1")?;
        ui.wait_for("id:debugger.show_invalid")?;
        ui.press("id:debugger.show_invalid")?;
        ui.wait_for("id:debugger.invalid_hits")?;
        ui.wait_for("unsaved source")?;
        ui.press("id:debugger.cancel")?;
        ui.wait_for_gone("id:debugger.done", gone)?;
        ui.press("Edit")?;
        ui.wait_for("id:debugger.hits")?;
        assert!(ui.screen().enabled("id:debugger.done")?);
        ui.press("id:debugger.jump_to_source")?;
        ui.wait_for_gone("id:debugger.done", gone)?;
        ui.wait_for("Editor 0 at 2")?;
        ui.press("Edit")?;
        ui.wait_for("id:debugger.point-2")?;
        ui.press("id:debugger.point-2")?;
        ui.type_text("id:debugger.hits", "7")?;
        ui.press("id:debugger.jump_to_source")?;
        ui.wait_for_gone("id:debugger.done", gone)?;
        ui.wait_for("Editor 0 at 3")?;
        ui.press("Edit")?;
        ui.wait_for("id:debugger.point-2")?;
        ui.press("id:debugger.point-2")?;
        assert_eq!(ui.screen().input_text("id:debugger.hits")?, Some("7"));
        Ok(())
    }

    #[test]
    fn f4_and_escape_keep_valid_edits() -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<Multiple>());
        cfg.viewport = Size::new(px(1100.), px(740.));
        let mut ui = Headless::start(cfg).unwrap();
        ui.wait_for("Edit")?;
        ui.press("Edit")?;
        ui.wait_for("id:debugger.condition")?;
        for (key, field, value) in [
            ("f4", "id:debugger.condition", "flag"),
            ("escape", "id:debugger.log", "log message"),
        ] {
            ui.type_text(field, value)?;
            ui.press_key(key)?;
            ui.wait_for_gone("id:debugger.done", std::time::Duration::from_secs(1))?;
            ui.wait_for("Editor 0 at 2")?;
            ui.press("Edit")?;
            ui.wait_for(field)?;
            assert_eq!(ui.screen().input_text(field)?, Some(value));
        }
        Ok(())
    }

    #[derive(Default)]
    struct DiskBreakpointProject {
        saved: std::sync::Mutex<
            std::collections::HashMap<PathBuf, open_deveco_core::DebugBreakpoints>,
        >,
    }

    impl open_deveco_core::ProjectService for DiskBreakpointProject {
        fn name(&self) -> &'static str {
            "disk-breakpoint-project"
        }
        fn detect_project(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: root
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("demo")
                    .to_owned(),
                root: root.to_path_buf(),
                bundle_name: Some("com.example.demo".into()),
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            let mut items = Vec::new();
            let mut entries: Vec<_> = std::fs::read_dir(root)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))?
                .filter_map(Result::ok)
                .collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                items.push(open_deveco_core::ProjectTreeItem {
                    relative_path: name.clone(),
                    name,
                    parent_relative_path: None,
                    depth: 0,
                    is_dir: false,
                    language: Some(open_deveco_core::LanguageId::ArkTs),
                    directory_role: None,
                    module_kind: None,
                    modified_ms: None,
                });
            }
            Ok(items)
        }
        fn read_project_file(&self, path: &Path) -> open_deveco_core::CoreResult<String> {
            std::fs::read_to_string(path)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
        }
        fn write_project_file(
            &self,
            path: &Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            std::fs::write(path, content)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
        }
        fn rename_project_file(&self, old: &Path, new: &Path) -> open_deveco_core::CoreResult<()> {
            std::fs::rename(old, new)
                .map_err(|e| open_deveco_core::CoreError::Internal(e.to_string()))
        }
        fn create_project_entry(
            &self,
            _: &Path,
            _: &Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(&self, _: &Path, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn index_resources(
            &self,
            _: &Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn watch_workspace(&self, _: &Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn watch_folders(&self, _: &[PathBuf]) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(
            &self,
            _: &Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn load_breakpoints(
            &self,
            root: &Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::DebugBreakpoints> {
            let key = open_deveco_core::path::normalize_workspace_path(root);
            Ok(self
                .saved
                .lock()
                .unwrap()
                .get(&key)
                .cloned()
                .unwrap_or_default())
        }
        fn save_breakpoints(
            &self,
            root: &Path,
            state: &open_deveco_core::DebugBreakpoints,
        ) -> open_deveco_core::CoreResult<()> {
            let key = open_deveco_core::path::normalize_workspace_path(root);
            self.saved.lock().unwrap().insert(key, state.clone());
            Ok(())
        }
    }

    static TEST_ROOTS: std::sync::Mutex<Option<(PathBuf, PathBuf)>> = std::sync::Mutex::new(None);

    #[component]
    fn PersistenceHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let (root_a, root_b) = TEST_ROOTS.lock().unwrap().clone().unwrap();
        let open_a = root_a.clone();
        let open_b = root_b.clone();
        view()
            .child(
                row()
                    .child(secondary_button("Open A", move || {
                        store::open_here(vec![open_a.clone()]);
                    }))
                    .child(secondary_button("Open B", move || {
                        store::open_here(vec![open_b.clone()]);
                    }))
                    .child(secondary_button("Back Welcome", store::back_to_welcome))
                    .child(secondary_button("Toggle Line 2", || {
                        store::toggle_breakpoint_at_line(1);
                    }))
                    .child(secondary_button("Toggle Line 3", || {
                        store::toggle_breakpoint_at_line(2);
                    }))
                    .child(secondary_button(
                        "Refresh Tree",
                        store::refresh_workspace_tree,
                    ))
                    .child(secondary_button("View Breakpoints", open)),
            )
            .child(
                row()
                    .gap_2()
                    .child(text(|| {
                        format!(
                            "proj={} count={}",
                            store::current_project_root()
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or(""),
                            store::all_breakpoints().len(),
                        )
                    }))
                    .child(text(|| {
                        format!(
                            "proj={} count={} exc={:?} native={:?}",
                            store::current_project_root()
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or(""),
                            store::all_breakpoints().len(),
                            store::exceptions(),
                            store::native_exceptions(),
                        )
                    }))
                    .child(text(|| {
                        store::all_breakpoints()
                            .first()
                            .map(|p| {
                                format!(
                                    "{}:after={}",
                                    p.file.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                                    p.after.is_some()
                                )
                            })
                            .unwrap_or_else(|| "after=none".to_string())
                    })),
            )
            .child(
                row()
                    .gap_2()
                    .child(text(|| {
                        store::all_breakpoints()
                            .first()
                            .map(|p| {
                                format!(
                                    "cond={:?}:hits={:?}:log={:?}",
                                    p.condition, p.hit_condition, p.log_message
                                )
                            })
                            .unwrap_or_else(|| "bp0=none".to_string())
                    }))
                    .child(text(|| {
                        store::all_breakpoints()
                            .get(1)
                            .map(|p| {
                                format!(
                                    "{}:{}:{}",
                                    p.file.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                                    p.line,
                                    p.enabled
                                )
                            })
                            .unwrap_or_else(|| "bp1=none".to_string())
                    })),
            )
            .child(window())
    }

    #[test]
    fn breakpoints_persist_isolate_prune_deleted_files_and_never_resurrect() -> Result<(), String> {
        use crate::services::{app_services, set_app_services};
        use open_deveco_core::ProjectService;
        use std::sync::Arc;

        struct Restore(open_deveco_core::AppServices);
        impl Drop for Restore {
            fn drop(&mut self) {
                set_app_services(self.0.clone());
                *TEST_ROOTS.lock().unwrap() = None;
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let root_a = dir.path().join("project_a");
        let root_b = dir.path().join("project_b");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();
        std::fs::write(root_a.join("Index.ets"), "a1\na2\na3\na4\n").unwrap();
        std::fs::write(root_a.join("Keep.ets"), "k1\nk2\nk3\nk4\n").unwrap();
        std::fs::write(root_b.join("Main.ets"), "b1\nb2\nb3\nb4\n").unwrap();

        let original = app_services();
        let _restore = Restore(original.clone());
        let project_svc = Arc::new(DiskBreakpointProject::default());
        set_app_services(open_deveco_core::AppServices {
            project: project_svc.clone(),
            ..original
        });

        *TEST_ROOTS.lock().unwrap() = Some((root_a.clone(), root_b.clone()));
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<PersistenceHarness>());
        cfg.viewport = Size::new(px(1100.), px(740.));
        let mut ui = Headless::start(cfg).unwrap();
        let gone = std::time::Duration::from_secs(1);

        // 1. Open Project A, add two line breakpoints, configure condition/hits/log/enabled & exceptions.
        ui.wait_for("Open A")?;
        ui.press("Open A")?;
        ui.wait_for("proj=project_a count=0")?;
        ui.press("Toggle Line 2")?;
        ui.press("Toggle Line 3")?;
        ui.wait_for("proj=project_a count=2")?;

        ui.press("View Breakpoints")?;
        ui.wait_for("id:debugger.point-0")?;
        ui.press("id:debugger.point-0")?;
        ui.wait_for("id:debugger.condition")?;
        ui.type_text("id:debugger.condition", "count > 5")?;
        ui.type_text("id:debugger.hits", "3")?;
        ui.type_text("id:debugger.log", "hit {count}")?;

        // Toggle enabled off on the second breakpoint via detail checkbox.
        ui.press("id:debugger.point-1")?;
        ui.wait_for("id:debugger.point_enabled")?;
        ui.press("id:debugger.point_enabled")?;

        // Enable ArkTS exceptions (Uncaught -> All) and C++ exceptions (true, false).
        ui.press("id:debugger.exceptions_row")?;
        ui.wait_for("id:debugger.exception_toggle")?;
        ui.press("id:debugger.exception_toggle")?;
        ui.press("id:debugger.exception_caught")?;
        ui.press("id:breakpoint_policy.native_row")?;
        ui.wait_for("id:breakpoint_policy.native_enabled")?;
        ui.press("id:breakpoint_policy.native_enabled")?;
        ui.press("id:breakpoint_policy.throw")?;
        ui.press("id:debugger.done")?;
        ui.wait_for_gone("id:debugger.done", gone)?;

        // 2. Return to Welcome, verify session state clears, and open Project B (isolated!).
        ui.press("Back Welcome")?;
        ui.wait_for("proj=project_a count=0 exc=None native=(false, false)")?;
        ui.press("Open B")?;
        ui.wait_for("proj=project_b count=0 exc=None native=(false, false)")?;
        ui.press("Toggle Line 2")?;
        ui.press("View Breakpoints")?;
        ui.wait_for("id:debugger.exception_toggle")?;
        ui.press("id:debugger.exception_toggle")?;
        ui.press("id:debugger.done")?;
        ui.wait_for_gone("id:debugger.done", gone)?;
        ui.wait_for("proj=project_b count=1 exc=Uncaught native=(false, false)")?;

        // 3. Reopen Project A: verify every field of A's breakpoints & exceptions survived!
        ui.press("Back Welcome")?;
        ui.press("Open A")?;
        ui.wait_for("proj=project_a count=2 exc=All native=(true, false)")?;
        ui.wait_for("cond=Some(\"count > 5\"):hits=Some(\"3\"):log=Some(\"hit {count}\")")?;
        ui.wait_for("Index.ets:3:false")?;

        // 4. Cancel after Remove must NOT delete; Done after Remove MUST permanently delete!
        ui.press("View Breakpoints")?;
        ui.wait_for("id:debugger.point-1")?;
        ui.press("id:debugger.point-1")?;
        ui.press("id:debugger.remove")?;
        ui.press("id:debugger.cancel")?;
        ui.wait_for_gone("id:debugger.done", gone)?;
        ui.wait_for("proj=project_a count=2")?;

        ui.press("View Breakpoints")?;
        ui.wait_for("id:debugger.point-1")?;
        ui.press("id:debugger.point-1")?;
        ui.press("id:debugger.remove")?;
        ui.press("id:debugger.done")?;
        ui.wait_for_gone("id:debugger.done", gone)?;
        ui.wait_for("proj=project_a count=1")?;

        // Reopen A: deleted breakpoint must NEVER resurrect, B stays isolated.
        ui.press("Back Welcome")?;
        ui.press("Open A")?;
        ui.wait_for("proj=project_a count=1 exc=All native=(true, false)")?;
        ui.press("Open B")?;
        ui.wait_for("proj=project_b count=1 exc=Uncaught native=(false, false)")?;

        // 5. Missing-file handling on reopen: add a breakpoint on a file in DB that gets deleted on disk.
        let deleted_file = root_a.join("Keep.ets");
        let mut saved_a = project_svc.load_breakpoints(&root_a).unwrap();
        saved_a.breakpoints.push(Point {
            file: deleted_file.clone(),
            line: 2,
            ..Default::default()
        });
        saved_a.breakpoints[0].after = Some((deleted_file.clone(), 2));
        project_svc.save_breakpoints(&root_a, &saved_a).unwrap();
        std::fs::remove_file(&deleted_file).unwrap();

        ui.press("Open A")?;
        ui.wait_for("proj=project_a count=1")?;
        ui.wait_for("Index.ets:after=false")?;
        let cleaned_a = project_svc.load_breakpoints(&root_a).unwrap();
        assert_eq!(cleaned_a.breakpoints.len(), 1);
        assert!(cleaned_a.breakpoints[0].after.is_none());
        // Re-creating the file later must not resurrect the pruned breakpoint!
        std::fs::write(&deleted_file, "new content\n").unwrap();
        ui.press("Back Welcome")?;
        ui.press("Open A")?;
        ui.wait_for("proj=project_a count=1")?;

        // 6. Missing-file handling while project is open (refresh tree after deleting Index.ets).
        std::fs::remove_file(root_a.join("Index.ets")).unwrap();
        ui.press("Refresh Tree")?;
        ui.wait_for("proj=project_a count=0")?;
        ui.press("Back Welcome")?;
        ui.press("Open A")?;
        ui.wait_for("proj=project_a count=0 exc=All native=(true, false)")?;
        Ok(())
    }

    #[component]
    fn MissingFileDialogHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let missing = std::env::temp_dir().join("open-deveco-missing-bp-file-258.ets");
        view()
            .child(primary_button("Open Missing", move || {
                edit(Point {
                    file: missing.clone(),
                    line: 4,
                    ..Default::default()
                })
            }))
            .child(text(|| {
                format!("Points {}", store::all_breakpoints().len())
            }))
            .child(window())
    }

    #[test]
    fn missing_file_breakpoint_flags_warning_disables_jump_and_removes_cleanly()
    -> Result<(), String> {
        let mut cfg = EngineConfig::new(nsh_testing::windowed_root::<MissingFileDialogHarness>());
        cfg.viewport = Size::new(px(1100.), px(740.));
        let mut ui = Headless::start(cfg).unwrap();
        let gone = std::time::Duration::from_secs(1);
        ui.wait_for("Open Missing")?;
        ui.press("Open Missing")?;
        ui.wait_for("id:debugger.missing_file_banner")?;
        assert!(!ui.screen().enabled("id:debugger.jump_to_source")?);
        ui.press("id:debugger.remove_missing")?;
        ui.wait_for_gone("id:debugger.missing_file_banner", gone)?;
        ui.press("id:debugger.done")?;
        ui.wait_for_gone("id:debugger.done", gone)?;
        ui.wait_for("Points 0")
    }
}
