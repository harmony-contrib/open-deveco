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
    BreakpointTarget as Target, ExceptionBreakpoints as Exceptions, SourceBreakpoint as Point,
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
fn close() {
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
    let (points, mode) = draft().with_untracked(|s| {
        (
            s.points.clone(),
            (s.exceptions != s.original_mode).then_some(s.exceptions),
        )
    });
    let native = draft().with_untracked(|s| s.native);
    store::update_breakpoints(points, mode);
    native.apply();
    close();
    true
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
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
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
        .child(text(tr(label)).text_size(px(13.)))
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
    collapsed: impl Fn() -> bool + Copy + 'static,
    expand: impl Fn() + 'static,
    enabled: impl Fn() -> bool + 'static,
    toggle: impl Fn() + 'static,
    editable: fn() -> bool,
) -> impl IntoElement {
    let checked = computed(enabled);
    row()
        .w_full()
        .h(px(23.))
        .rounded(px(4.))
        .hover(|s| s.bg(|| theme().accent))
        .child(
            button()
                .accessibility_label(name.clone())
                .w(px(18.))
                .h(px(18.))
                .items_center()
                .justify_center()
                .rounded(px(3.))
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
                .hover(|s| s.bg(|| theme().sidebar_accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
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
                    || color(theme().muted_foreground),
                )),
        )
        .child(lucide_icon(icon, 14., || color(theme().destructive)))
        .child(
            text(name)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .min_w(px(0.))
                .truncate(),
        )
}

fn file_group(path: Group, name: String, collapsed: bool) -> impl IntoElement {
    let file = path.clone();
    let bulk = path.clone();
    group_row(
        name.into(),
        path.icon(),
        move || collapsed,
        move || {
            draft().update(|s| {
                if !s.collapsed.remove(&path) {
                    s.collapsed.insert(path.clone());
                }
            })
        },
        move || {
            draft().with(|s| {
                s.points
                    .iter()
                    .filter(|p| Group::of(p) == file)
                    .all(|p| p.enabled)
            })
        },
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
        .pr_1p5()
        .flex_col()
        .gap_1()
        .child(
            row()
                .child(symbolic::add_menu())
                .child(
                    icon_button(Lucide::Minus, tr("debugger.remove"), || false, remove)
                        .disabled(|| draft().with(|s| s.selected.is_none())),
                )
                .child(icon_button(
                    Lucide::ListChecks,
                    tr("debugger.group"),
                    || draft().with(|s| s.grouped),
                    || draft().update(|s| s.grouped = !s.grouped),
                ))
                .child(symbolic::other_menu()),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.))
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
                            || draft().with(|s| s.hide_exceptions),
                            || draft().update(|s| s.hide_exceptions = !s.hide_exceptions),
                            || draft().with(|s| s.exceptions != Exceptions::None),
                            toggle_exceptions,
                            can_toggle_exceptions,
                        ))
                        .child(when(
                            || draft().with(|s| !s.hide_exceptions),
                            || {
                                row()
                                    .pl(px(36.))
                                    .rounded(px(4.))
                                    .hover(|s| s.bg(|| theme().sidebar_accent))
                                    .style_when(
                                        || {
                                            draft().with(|s| {
                                                s.selected.is_none() && !s.native_selected
                                            })
                                        },
                                        |v| v.bg(|| theme().accent),
                                    )
                                    .child(
                                        button()
                                            .accessibility_label(tr("debugger.enabled"))
                                            .w(px(18.))
                                            .h(px(18.))
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(3.))
                                            .hover(|s| s.bg(|| theme().accent))
                                            .focus_visible(|s| {
                                                s.outline(px(2.)).outline_color(|| theme().ring)
                                            })
                                            .on_press(toggle_exceptions)
                                            .disabled(|| !can_toggle_exceptions())
                                            .child(lucide_icon(
                                                || {
                                                    if draft()
                                                        .with(|s| s.exceptions != Exceptions::None)
                                                    {
                                                        Lucide::SquareCheck
                                                    } else {
                                                        Lucide::Square
                                                    }
                                                },
                                                15.,
                                                || color(theme().muted_foreground),
                                            )),
                                    )
                                    .child(lucide_icon(Lucide::Zap, 14., || {
                                        color(theme().destructive)
                                    }))
                                    .child(
                                        button()
                                            .test_id("debugger.exceptions_row")
                                            .flex_1()
                                            .h(px(24.))
                                            .justify_center()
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
                                                    .text_size(px(13.)),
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
                                let toggle = move || {
                                    draft().update(|s| {
                                        if let Some(p) = s.points.get_mut(i) {
                                            p.enabled = !p.enabled;
                                        }
                                    })
                                };
                                let item = row()
                                    .pl(px(36.))
                                    .rounded(px(4.))
                                    .hover(|s| s.bg(|| theme().sidebar_accent))
                                    .style_when(
                                        move || draft().with(|s| s.selected == Some(i)),
                                        |v| v.bg(|| theme().accent),
                                    )
                                    .child(
                                        button()
                                            .accessibility_label(tr("debugger.enabled"))
                                            .w(px(18.))
                                            .h(px(18.))
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(3.))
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
                                                || color(theme().muted_foreground),
                                            )),
                                    )
                                    .child(
                                        button()
                                            .test_id(&format!("debugger.point-{i}"))
                                            .min_w(px(0.))
                                            .flex_1()
                                            .h(px(24.))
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
                                            .child(lucide_icon(icon, 13., move || {
                                                color(if enabled() {
                                                    theme().destructive
                                                } else {
                                                    theme().muted_foreground
                                                })
                                            }))
                                            .child(
                                                text(name)
                                                    .style_when(
                                                        move || {
                                                            draft().with(|s| s.error(i).is_some())
                                                        },
                                                        |v| v.text_color(|| theme().destructive),
                                                    )
                                                    .truncate()
                                                    .text_size(px(13.)),
                                            ),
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
                .child(check(
                    "debugger.enabled",
                    move || draft().with(|s| s.points.get(i).is_some_and(|p| p.enabled)),
                    move || {
                        draft().update(|s| {
                            if let Some(p) = s.points.get_mut(i) {
                                p.enabled = !p.enabled;
                            }
                        })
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
                body = body.child(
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
                                    .test_id("debugger.jump_to_source"),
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
                .flex_col()
                .child(
                    super::modal_background(symbolic::is_open)
                        .flex_col()
                        .bg(|| theme().sidebar)
                        .text_color(|| theme().foreground)
                        .child(window_title_bar(
                            Lucide::CircleDot,
                            tr("debugger.title"),
                            None,
                        ))
                        .child(
                            view().w_full().flex_1().min_h(px(0.)).px_3().pt_2().child(
                                h_resizable()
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
                                            scroll().size_full().child(
                                                view()
                                                    .w_full()
                                                    .min_w(px(0.))
                                                    .pl_1p5()
                                                    .py_1()
                                                    .child(options(project)),
                                            ),
                                        ),
                                    ),
                            ),
                        )
                        .child(
                            row()
                                .w_full()
                                .p_3()
                                .justify_end()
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
}
