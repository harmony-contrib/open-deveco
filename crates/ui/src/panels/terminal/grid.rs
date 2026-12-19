//! Lay out a stable list of PTYs. Moving a divider or splitting a leaf must
//! never remount a running grid, even when a nested sibling is closed.
use super::*;
use crate::store::terminal::{Direction, Layout};
use nsh_core::Cursor;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
#[derive(Clone, Copy, PartialEq)]
struct Handle {
    id: u64,
    axis: Direction,
    bounds: Rect,
    weight: f32,
    extent: f32,
}
#[derive(Clone, Default, PartialEq)]
struct Grid {
    panes: Vec<(u64, Rect)>,
    handles: Vec<Handle>,
}
impl Grid {
    fn arrange(&mut self, layout: &Layout, r: Rect) {
        match layout {
            Layout::Leaf(id) => self.panes.push((*id, r)),
            Layout::Pair {
                key,
                axis,
                weight,
                first,
                second,
            } => {
                let extent = match axis {
                    Direction::Right => r.w,
                    Direction::Down => r.h,
                };
                let at = (extent * weight).round();
                let (a, b, h) = match axis {
                    Direction::Right => (
                        Rect {
                            w: (at - 1.).max(0.),
                            ..r
                        },
                        Rect {
                            x: r.x + at + 1.,
                            w: (r.w - at - 1.).max(0.),
                            ..r
                        },
                        Rect {
                            x: r.x + at - 3.,
                            w: 6.,
                            ..r
                        },
                    ),
                    Direction::Down => (
                        Rect {
                            h: (at - 1.).max(0.),
                            ..r
                        },
                        Rect {
                            y: r.y + at + 1.,
                            h: (r.h - at - 1.).max(0.),
                            ..r
                        },
                        Rect {
                            y: r.y + at - 3.,
                            h: 6.,
                            ..r
                        },
                    ),
                };
                self.handles.push(Handle {
                    id: *key,
                    axis: *axis,
                    bounds: h,
                    weight: *weight,
                    extent,
                });
                self.arrange(first, a);
                self.arrange(second, b);
            }
        }
    }
}
fn positioned(bounds: impl Fn() -> Rect + Copy + 'static) -> View {
    view()
        .absolute()
        .left(move || px(bounds().x))
        .top(move || px(bounds().y))
        .w(move || px(bounds().w))
        .h(move || px(bounds().h))
}
fn handle(data: ReadSignal<Handle>) -> impl IntoElement {
    let Handle { id, axis, .. } = data.get_untracked();
    let start = stored(0.5_f32);
    let right = axis == Direction::Right;
    let line = if right {
        view().h_full().w(px(1.))
    } else {
        view().w_full().h(px(1.))
    };
    positioned(move || data.get().bounds)
        .test_id(&format!("terminal-divider-{id}"))
        .items_center()
        .justify_center()
        .cursor(if right {
            Cursor::ColResize
        } else {
            Cursor::RowResize
        })
        .role(AccessibilityRole::Adjustable)
        .claim_touches(TouchClaim::on_start())
        .keep_touches(true)
        .on_responder_grant(move |_: &ResponderEvent| {
            start.replace(data.get_untracked().weight);
        })
        .on_responder_move(move |e: &ResponderEvent| {
            let extent = data.get_untracked().extent.max(1.);
            let min = ((if right { 100. } else { 54. }) / extent).min(0.5);
            let delta = if right {
                e.gesture.delta.x.0
            } else {
                e.gesture.delta.y.0
            };
            terminal::resize(id, (start.get() + delta / extent).clamp(min, 1. - min));
        })
        .on_press(move |e: &PressEvent| {
            if e.clicks == 2 {
                terminal::resize(id, 0.5)
            }
        })
        .hover(|s| s.bg(|| theme().ring))
        .child(line.bg(|| theme().border))
}
pub(super) fn grid(dock: Dock, service: Arc<dyn TerminalService>) -> View {
    let size = signal((0f32, 0f32));
    let grid = computed(move || {
        let (w, h) = size.get();
        let mut grid = Grid::default();
        if let Some(tree) = terminal::layout() {
            grid.arrange(
                &tree,
                Rect {
                    w,
                    h,
                    ..Default::default()
                },
            );
        }
        grid
    });
    view()
        .flex_1()
        .w_full()
        .min_h(px(0.))
        .relative()
        .overflow_hidden()
        .on_layout(move |r: &Bounds<Points>| {
            let next = (r.size.width.0, r.size.height.0);
            if next != size.get_untracked() {
                size.set(next);
            }
        })
        .child(each(
            terminal::pane_list,
            |p| (p.id, p.generation),
            move |p, _| {
                let pane = p.get_untracked();
                let id = pane.id;
                let bounds = computed(move || {
                    grid.with(|g| g.panes.iter().find(|(k, _)| *k == id).map(|(_, r)| *r))
                });
                positioned(move || bounds.get().unwrap_or_default())
                    .flex_col()
                    .overflow_hidden()
                    .style_when(move || bounds.get().is_none(), |s| s.hidden())
                    .child(session::pane(pane, dock, service.clone()))
            },
        ))
        .child(each(
            move || grid.with(|g| g.handles.clone()),
            |h| h.id,
            move |data, _| handle(data),
        ))
}
