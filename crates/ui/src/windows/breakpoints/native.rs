//! C++ exception filters are independent from the ArkTS/JS notification mode.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Exceptions {
    original: (bool, bool),
    hidden: bool,
    enabled: bool,
    caught: bool,
    thrown: bool,
}

impl Exceptions {
    pub(super) fn load() -> Self {
        Self::from_filters(store::native_exceptions())
    }

    fn from_filters((caught, thrown): (bool, bool)) -> Self {
        let enabled = caught || thrown;
        Self {
            original: (caught, thrown),
            hidden: false,
            enabled,
            caught: !enabled || caught,
            thrown: !enabled || thrown,
        }
    }

    fn filters(self) -> (bool, bool) {
        (self.enabled && self.caught, self.enabled && self.thrown)
    }

    pub(super) fn changed_filters(self) -> Option<(bool, bool)> {
        let next = self.filters();
        (next != self.original).then_some(next)
    }
}

fn enabled() -> bool {
    draft().with(|s| s.native.enabled)
}

fn toggle() {
    draft().update(|s| {
        let native = &mut s.native;
        native.enabled = !native.enabled;
        if native.enabled && !native.caught && !native.thrown {
            native.caught = true;
            native.thrown = true;
        }
    })
}

pub(super) fn group() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .child(group_row(
            tr("breakpoint_policy.cpp_exceptions")(),
            Lucide::Zap,
            (
                || draft().with(|s| s.native.hidden),
                || draft().update(|s| s.native.hidden = !s.native.hidden),
            ),
            (enabled, enabled),
            toggle,
            || true,
        ))
        .child(when(
            || draft().with(|s| !s.native.hidden),
            || {
                let selected = || draft().with(|s| s.selected.is_none() && s.native_selected);
                row()
                    .pl(px(36.))
                    .pr_1()
                    .rounded(px(4.))
                    .bg(move || crate::controls::item_background(selected(), false))
                    .hover(move |s| {
                        s.bg(move || crate::controls::item_background(selected(), true))
                    })
                    .child(
                        button()
                            .w(px(18.))
                            .h(px(18.))
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .cursor_pointer()
                            .hover(|s| s.bg(|| theme().accent))
                            .accessibility_label(tr("debugger.enabled"))
                            .selected(enabled)
                            .on_press(toggle)
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                            .child(lucide_icon(
                                || {
                                    if enabled() {
                                        Lucide::SquareCheck
                                    } else {
                                        Lucide::Square
                                    }
                                },
                                15.,
                                || {
                                    color(if enabled() {
                                        theme().ring
                                    } else {
                                        theme().muted_foreground
                                    })
                                },
                            )),
                    )
                    .child(lucide_icon(Lucide::Zap, 14., || {
                        color(if enabled() {
                            theme().destructive
                        } else {
                            theme().muted_foreground
                        })
                    }))
                    .child(
                        button()
                            .test_id("breakpoint_policy.native_row")
                            .selected(selected)
                            .flex_1()
                            .min_w(px(0.))
                            .h(px(24.))
                            .px_1()
                            .flex_row()
                            .items_center()
                            .cursor_pointer()
                            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                            .on_press(|| {
                                draft().update(|s| {
                                    s.selected = None;
                                    s.native_selected = true;
                                })
                            })
                            .child(
                                text(tr("breakpoint_policy.any"))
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
}

pub(super) fn options() -> View {
    view()
        .w_full()
        .flex_col()
        .gap_2()
        .child(
            text(tr("breakpoint_policy.any"))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(14.)),
        )
        .child(
            check("debugger.enabled", enabled, toggle).test_id("breakpoint_policy.native_enabled"),
        )
        .child(
            check(
                "breakpoint_policy.catch",
                || draft().with(|s| s.native.caught),
                || {
                    draft().update(|s| {
                        s.native.caught = !s.native.caught;
                        if !s.native.caught && !s.native.thrown {
                            s.native.enabled = false;
                        }
                    })
                },
            )
            .disabled(|| !enabled())
            .test_id("breakpoint_policy.catch"),
        )
        .child(
            check(
                "breakpoint_policy.throw",
                || draft().with(|s| s.native.thrown),
                || {
                    draft().update(|s| {
                        s.native.thrown = !s.native.thrown;
                        if !s.native.caught && !s.native.thrown {
                            s.native.enabled = false;
                        }
                    })
                },
            )
            .disabled(|| !enabled())
            .test_id("breakpoint_policy.throw"),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initial_filters_and_draft_activation_are_independent() {
        let mut d = Exceptions::from_filters((false, false));
        assert!(!d.enabled && d.caught && d.thrown);
        assert_eq!(d.filters(), (false, false));
        d.enabled = true;
        d.thrown = false;
        assert_eq!(d.filters(), (true, false));
        assert_eq!(d.original, (false, false));
        for filters in [(true, false), (false, true), (true, true)] {
            assert_eq!(Exceptions::from_filters(filters).filters(), filters);
        }
    }
}
