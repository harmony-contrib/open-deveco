//! Geometry shared by the embedded surface and native windows.
use nsh_core::element::{desktop, keyboard_height, reserved_regions, safe_area, window};
use nsh_core::prelude::*;

/// Narrow the usable rectangle to the largest contiguous pane around each
/// hinge or camera. The OS reports physical edges in surface coordinates.
pub(super) fn avoided() -> EdgeInsets {
    let mut edges = safe_area();
    edges.bottom = edges.bottom.max(keyboard_height());
    let regions = reserved_regions();
    let size = window();
    for region in regions.iter() {
        let rect = region.bounds;
        let (l, r) = (edges.left.0, size.width.0 - edges.right.0);
        let (t, b) = (edges.top.0, size.height.0 - edges.bottom.0);
        if rect.right().0 <= l || rect.left().0 >= r || rect.bottom().0 <= t || rect.top().0 >= b {
            continue;
        }
        let panes = [
            (
                (rect.left().0 - l) * (b - t),
                EdgeInsets {
                    right: size.width - rect.left(),
                    ..edges
                },
            ),
            (
                (r - rect.right().0) * (b - t),
                EdgeInsets {
                    left: rect.right(),
                    ..edges
                },
            ),
            (
                (rect.top().0 - t) * (r - l),
                EdgeInsets {
                    bottom: size.height - rect.top(),
                    ..edges
                },
            ),
            (
                (b - rect.bottom().0) * (r - l),
                EdgeInsets {
                    top: rect.bottom(),
                    ..edges
                },
            ),
        ];
        if let Some((_, pane)) = panes
            .into_iter()
            .filter(|(area, _)| *area > 0.)
            .max_by(|a, b| a.0.total_cmp(&b.0))
        {
            edges = pane;
        }
    }
    edges
}

/// Keep absolute layers inside a separate, unpadded containing block.
/// A keyboard extending over the home indicator occupies that edge once.
pub(crate) fn surface() -> View {
    view()
        .w_full()
        .h_full()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .bg(|| nsh_base::theme().background)
        .inset_padding(avoided)
}

/// NSH reserves the horizontal intersection with native controls and animates
/// changes when entering fullscreen. Padding on this node would override it.
pub(crate) fn title_bar(minimum: f32) -> nsh_base::TitleBarElement {
    nsh_base::title_bar()
        .w_full()
        .min_w(px(0.))
        .flex_shrink_0()
        .h(move || {
            let base = desktop::title_bar().top.max(px(minimum.max(34.)));
            // Native title bars keep their desktop height at the default
            // text size and follow the title, toolbar line and project badge
            // at larger sizes.
            let scale = crate::controls::text_scale();
            let text = (13.0 * scale * 1.2 + 18.0).max(20.0 * scale + 10.0);
            px(base.0.max(text))
        })
}

pub(crate) fn centered_title() -> View {
    let offset = computed(|| {
        let bar = desktop::title_bar();
        let safe = avoided();
        if safe.top >= bar.top {
            return 0.;
        }
        (bar.right.0 - safe.right.0).max(0.) - (bar.left.0 - safe.left.0).max(0.)
    });
    view()
        .flex_1()
        .min_w(px(0.))
        .overflow_hidden()
        .pl(move || px(offset.get().max(0.)))
        .pr(move || px((-offset.get()).max(0.)))
        .flex_row()
        .items_center()
        .justify_center()
}

/// A command palette is a separate window. Unlike an inline NSH modal,
/// closing it restores the window but not the input that owned the caret.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum InputFocus {
    #[default]
    None,
    Field(ElementRef),
    Source(ComponentRef<nsh_base::editor::Editor>),
}

#[derive(Clone, Copy, Default)]
struct RecentInputFocus(InputFocus);

impl InputFocus {
    pub(crate) fn current() -> Self {
        crate::projects::local::<Self>().get_untracked()
    }

    /// Focus temporarily moves to menus and dialogs. Dialogs use the last
    /// focused input when the current focus has already been released.
    pub(crate) fn capture() -> Self {
        if nsh_core::prelude::try_global::<()>().is_none() {
            return Self::None;
        }
        let current = Self::current();
        if current != Self::None {
            current
        } else {
            crate::projects::local::<RecentInputFocus>().with(|focus| focus.0)
        }
    }

    pub(crate) fn changed(self, active: bool) {
        let focus = crate::projects::local::<Self>();
        if active {
            focus.set(self);
            crate::projects::local::<RecentInputFocus>().set(RecentInputFocus(self));
        } else if focus.get_untracked() == self {
            focus.set(Self::None);
        }
    }

    pub(crate) fn restore(self) {
        match self {
            Self::None => {}
            Self::Field(field) => field.focus(),
            Self::Source(handle) => {
                if let Some(api) = handle.api::<nsh_base::editor::EditorApi>() {
                    api.focus();
                }
            }
        }
    }
}

/// An input can already be focused when the keyboard appears or grows.
/// Reveal after layout so all ancestor scroll views have the new bounds.
pub(crate) fn reveal_field(field: ElementRef) {
    let active = signal(false);
    let focus = crate::projects::local::<InputFocus>();
    let recent = crate::projects::local::<RecentInputFocus>();
    field.on_focus_in(move || {
        active.set(true);
        let this = InputFocus::Field(field);
        focus.set(this);
        recent.set(RecentInputFocus(this));
    });
    field.on_focus_out(move || {
        active.set(false);
        if focus.get_untracked() == InputFocus::Field(field) {
            focus.set(InputFocus::None);
        }
    });
    effect(move || {
        if active.get() && keyboard_height().0 > 0. {
            nsh_core::element::after_render(move || {
                if active.get_untracked() {
                    field.reveal(Default::default());
                }
            });
        }
    });
}

/// Preserve the intrinsic width of tool rows and split views. Only the
/// content scrolls when it cannot fit. The title and footer stay reachable.
pub(crate) fn horizontal(minimum: f32, content: impl IntoElement) -> impl IntoElement {
    let width = signal(px(minimum));
    scroll()
        .horizontal()
        .flex_1()
        .min_w(px(0.))
        .min_h(px(0.))
        .w_full()
        .h_full()
        .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.max(px(minimum))))
        .child(view().w(move || width.get()).h_full().child(content))
}

#[cfg(test)]
mod tests;
