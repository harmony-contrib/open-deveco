//! Run → View Breakpoints. Edits stay local until Done.
use super::{tool_window, window_title_bar};
use crate::{
    controls::{
        icon_button, icon_menu_action, lucide_icon, primary_button, secondary_icon_button,
        text_field, with_context_menu,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    store,
};
use nsh_base::{button, h_resizable, resizable_panel, theme};
use nsh_core::{desktop::WindowKind, prelude::*};
use open_deveco_core::{ExceptionBreakpoints as Exceptions, SourceBreakpoint as Point};

#[derive(Default, Clone)]
struct Draft {
    open: bool,
    points: Vec<Point>,
    selected: Option<usize>,
    exceptions: Exceptions,
    original_mode: Exceptions,
    caught: bool,
    grouped: bool,
    collapsed: std::collections::BTreeSet<std::path::PathBuf>,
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

fn start(point: Option<Point>) {
    let mut points = store::all_breakpoints();
    let selected = point.map(|p| {
        points
            .iter()
            .position(|v| p.file == v.file && p.line == v.line)
            .unwrap_or_else(|| {
                points.push(p);
                points.len() - 1
            })
    });
    let exceptions = store::displayed_exceptions();
    draft().set(Draft {
        open: true,
        points,
        selected,
        exceptions,
        original_mode: exceptions,
        caught: exceptions == Exceptions::All,
        grouped: true,
        ..Default::default()
    });
}
pub(crate) fn open() {
    start(None)
}
pub(crate) fn edit(bp: Point) {
    start(Some(bp))
}
fn invalid() -> bool {
    draft().with(|s| {
        s.points.iter().any(|p| {
            p.hit_condition
                .as_ref()
                .is_some_and(|n| !n.trim().parse::<u64>().is_ok_and(|count| count > 0))
        })
    })
}
fn done() {
    if invalid() {
        return;
    }
    let (points, mode) = draft().with_untracked(|s| {
        (
            s.points.clone(),
            (s.exceptions != s.original_mode).then_some(s.exceptions),
        )
    });
    store::update_breakpoints(points, mode);
    close();
}

pub(crate) fn toggle() {
    store::toggle_breakpoint_at_line(store::editor_cursor_pos().0.saturating_sub(1));
}
pub(crate) fn toggle_enabled() {
    let Some(point) = store::line_breakpoint(store::editor_cursor_pos().0.saturating_sub(1)) else {
        return;
    };
    let mut items = store::all_breakpoints();
    if let Some(p) = items
        .iter_mut()
        .find(|p| p.file == point.file && p.line == point.line)
    {
        p.enabled = !p.enabled;
        store::update_breakpoints(items, None)
    }
}

fn add() {
    if let Some(p) = store::line_breakpoint(store::editor_cursor_pos().0.saturating_sub(1)) {
        draft().update(|s| {
            let index = s
                .points
                .iter()
                .position(|v| p.file == v.file && p.line == v.line)
                .unwrap_or_else(|| {
                    s.points.push(p);
                    s.points.len() - 1
                });
            s.selected = Some(index);
        });
    }
}
fn remove() {
    draft().update(|s| {
        if let Some(i) = s.selected.take() {
            s.points.remove(i);
        }
    })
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

fn file_group(path: std::path::PathBuf, name: String, collapsed: bool) -> impl IntoElement {
    let file = path.clone();
    let bulk = path.clone();
    group_row(
        name.into(),
        Lucide::CircleDot,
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
                    .filter(|p| p.file == file)
                    .all(|p| p.enabled)
            })
        },
        move || {
            draft().update(|s| {
                let enabled = s.points.iter().any(|p| p.file == bulk && !p.enabled);
                for p in s.points.iter_mut().filter(|p| p.file == bulk) {
                    p.enabled = enabled;
                }
            })
        },
        || true,
    )
}

fn jump_selected() {
    let target = draft().with_untracked(|s| s.selected.and_then(|i| s.points.get(i)).cloned());
    if let Some(p) = target {
        store::open_diagnostic_location(p.file, p.line, 1);
    }
}

pub(crate) fn source_preview_lines(
    content: &str,
    line1: u32,
    context: usize,
) -> Vec<(u32, String, bool)> {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }
    let idx = line1.saturating_sub(1) as usize;
    let start = idx.saturating_sub(context);
    let end = (idx + context + 1).min(lines.len());
    (start..end)
        .map(|i| {
            let num = (i + 1) as u32;
            (num, lines[i].to_owned(), i == idx)
        })
        .collect()
}

fn preview_for_point(path: &std::path::Path, line1: u32) -> Vec<(u32, String, bool)> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    source_preview_lines(&content, line1, 5)
}

fn list() -> impl IntoElement {
    let rows = computed(|| {
        draft().with(|s| {
            let mut points = s
                .points
                .iter()
                .enumerate()
                .map(|(i, p)| (i, p.file.clone(), p.line))
                .collect::<Vec<_>>();
            if s.grouped {
                points.sort_by_key(|(_, file, line)| (file.clone(), *line))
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
                .child(
                    icon_button(Lucide::Plus, tr("debugger.add_point"), || false, add)
                        .disabled(|| store::active_file_index().is_none()),
                )
                .child(
                    icon_button(Lucide::Minus, tr("debugger.remove"), || false, remove)
                        .disabled(|| draft().with(|s| s.selected.is_none())),
                )
                .child(icon_button(
                    Lucide::ListChecks,
                    tr("debugger.group"),
                    || draft().with(|s| s.grouped),
                    || draft().update(|s| s.grouped = !s.grouped),
                )),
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
                            tr("debugger.exceptions")(),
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
                                        || draft().with(|s| s.selected.is_none()),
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
                                            .flex_1()
                                            .h(px(24.))
                                            .justify_center()
                                            .focus_visible(|s| {
                                                s.outline(px(2.)).outline_color(|| theme().ring)
                                            })
                                            .on_press(|| draft().update(|s| s.selected = None))
                                            .child(
                                                text(tr("debugger.on_exception"))
                                                    .text_size(px(13.)),
                                            ),
                                    )
                            },
                        ))
                        .child(dynamic(move || {
                            let (items, grouped, collapsed) = rows.get();
                            let mut list = view().flex_col().w_full();
                            let mut last = None;
                            for (i, path, line) in items {
                                let name = path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_string();
                                if grouped {
                                    let hidden = collapsed.contains(&path);
                                    if last.as_ref() != Some(&path) {
                                        list = list.child(file_group(
                                            path.clone(),
                                            name.clone(),
                                            hidden,
                                        ));
                                        last = Some(path.clone());
                                    }
                                    if hidden {
                                        continue;
                                    }
                                }
                                let select = move || draft().update(|s| s.selected = Some(i));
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
                                            .min_w(px(0.))
                                            .flex_1()
                                            .h(px(24.))
                                            .focus_visible(|s| {
                                                s.outline(px(2.)).outline_color(|| theme().ring)
                                            })
                                            .on_press(move || {
                                                select();
                                                let now = std::time::Instant::now();
                                                if last_click.replace(Some(now)).is_some_and(|t| {
                                                    now.duration_since(t)
                                                        < std::time::Duration::from_millis(450)
                                                }) {
                                                    last_click.set(None);
                                                    jump_selected();
                                                }
                                            })
                                            .flex_row()
                                            .items_center()
                                            .gap_1p5()
                                            .child(lucide_icon(Lucide::CircleDot, 13., move || {
                                                color(if enabled() {
                                                    theme().destructive
                                                } else {
                                                    theme().muted_foreground
                                                })
                                            }))
                                            .child(
                                                text(format!("{name}:{line}"))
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
                                            select,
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
                        if let Some(i) = s.selected {
                            *access(&mut s.points[i]) =
                                (!v.trim().is_empty()).then(|| v.to_owned());
                        }
                    })
                }),
        )
}

fn options() -> impl IntoElement {
    let selected = computed(|| draft().with(|s| s.selected));
    dynamic(move || {
        let mut body = view().w_full().min_w(px(0.)).flex_col().gap_3();
        if let Some(i) = selected.get() {
            body = body
                .child(
                    text(move || {
                        draft().with(|s| {
                            s.points
                                .get(i)
                                .map(|p| format!("{}:{}", p.file.display(), p.line))
                                .unwrap_or_default()
                        })
                    })
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .text_size(px(14.)),
                )
                .child(check(
                    "debugger.enabled",
                    move || draft().with(|s| s.points.get(i).is_some_and(|p| p.enabled)),
                    move || draft().update(|s| s.points[i].enabled = !s.points[i].enabled),
                ))
                .child(field("debugger.condition", |p| &mut p.condition))
                .child(field("debugger.hits", |p| &mut p.hit_condition))
                .child(field("debugger.log", |p| &mut p.log_message))
                .child(
                    text(tr("debugger.log_hint"))
                        .text_size(px(12.))
                        .text_color(|| theme().muted_foreground),
                )
                .child(when(invalid, || {
                    text(tr("debugger.invalid")).text_color(|| theme().destructive)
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
                                        jump_selected,
                                    )
                                    .test_id("debugger.jump_to_source"),
                                ),
                        )
                        .child(dynamic(move || {
                            let point = draft().with(|s| s.points.get(i).cloned());
                            let lines = point
                                .map(|p| preview_for_point(&p.file, p.line))
                                .unwrap_or_default();
                            if lines.is_empty() {
                                return view()
                                    .p_2()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(|| theme().border)
                                    .child(
                                        text(tr("debugger.no_preview"))
                                            .text_size(px(12.))
                                            .text_color(|| theme().muted_foreground),
                                    );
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
                                        .px_1()
                                        .rounded(px(2.))
                                        .style_when(move || is_target, |v| v.bg(|| theme().accent))
                                        .child(
                                            text(format!("{num:>4}"))
                                                .w(px(36.))
                                                .text_size(px(11.5))
                                                .text_color(|| theme().muted_foreground),
                                        )
                                        .child(
                                            text(code)
                                                .flex_1()
                                                .min_w(px(0.))
                                                .truncate()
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
                        })),
                );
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
        || {
            crate::modals::dismiss_on_escape(close);
            view()
                .w_full()
                .h_full()
                .flex_col()
                .bg(|| theme().sidebar)
                .text_color(|| theme().foreground)
                .on_key_down(|e: &nsh_core::KeyEvent| {
                    if e.key.as_ref() == "F4" {
                        jump_selected();
                    }
                })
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
                                    .child(list()),
                            )
                            .child(
                                resizable_panel().min_size(px(268.)).child(
                                    scroll().size_full().child(
                                        view()
                                            .w_full()
                                            .min_w(px(0.))
                                            .pl_1p5()
                                            .py_1()
                                            .child(options()),
                                    ),
                                ),
                            ),
                    ),
                )
                .child(
                    row().w_full().p_3().justify_end().child(
                        primary_button(tr("debugger.done"), done)
                            .test_id("debugger.done")
                            .disabled(invalid),
                    ),
                )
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
}
