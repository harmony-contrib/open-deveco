//! Editor controls along the bottom edge of the workspace.
use crate::{
    controls::{
        context_menu_radio_action, context_submenu, hint_tooltip, icon_button, icon_menu_action,
        icon_menu_check_action, icon_menu_radio_action, lucide_icon, menu_divider, popup_menu,
    },
    i18n::tr,
    icons::Lucide,
    store::{
        self, RightPanelTab,
        format::{self, Ending},
    },
};
use nsh_base::theme;
use nsh_core::prelude::*;
use open_deveco_core::FileEncoding;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusWidget {
    Vcs,
    Problems,
    Lsp,
    Notifications,
    Language,
    Position,
    Ending,
    Encoding,
    Indent,
}

impl StatusWidget {
    pub(crate) const ALL: [Self; 9] = [
        Self::Vcs,
        Self::Problems,
        Self::Lsp,
        Self::Notifications,
        Self::Language,
        Self::Position,
        Self::Ending,
        Self::Encoding,
        Self::Indent,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Vcs => "status_bar.vcs",
            Self::Problems => "tabs.problems",
            Self::Lsp => "status_bar.lsp",
            Self::Notifications => "tabs.notifications",
            Self::Language => "inline.language",
            Self::Position => "navigation.goto",
            Self::Ending => "navigation.ending",
            Self::Encoding => "navigation.encoding",
            Self::Indent => "navigation.indent",
        }
    }
}

#[derive(Clone, Debug)]
struct StatusVisibility(u16);

impl Default for StatusVisibility {
    fn default() -> Self {
        Self(u16::MAX)
    }
}

pub(crate) fn widget_visible(widget: StatusWidget) -> bool {
    let bit = 1u16 << (widget as u8);
    crate::projects::local::<StatusVisibility>().with(|v| (v.0 & bit) != 0)
}

pub(crate) fn toggle_widget(widget: StatusWidget) {
    let bit = 1u16 << (widget as u8);
    crate::projects::local::<StatusVisibility>().update(|v| v.0 ^= bit);
}

pub(crate) fn customize_menu() -> impl IntoElement {
    popup_menu()
        .placement(Placement::Top)
        .trigger(
            view()
                .test_id("status-customize")
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .h(px(22.))
                .w(px(22.))
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("status_bar.customize")))
                .child(lucide_icon(Lucide::SlidersHorizontal, 12., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(heading("status_bar.customize"))
        .children(StatusWidget::ALL.into_iter().map(|widget| {
            icon_menu_check_action(
                move || widget_visible(widget),
                tr(widget.key()),
                move || toggle_widget(widget),
            )
        }))
}

pub(crate) fn lsp_status_control() -> impl IntoElement {
    let indexing = move || store::activity().is_some();
    let servers = [
        ("@arkts/language-server", "ArkTS / TS"),
        ("clangd", "C / C++"),
        ("rust-analyzer", "Rust"),
    ];
    popup_menu()
        .placement(Placement::Top)
        .trigger(
            view()
                .test_id("status-lsp")
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .h(px(22.))
                .px_1p5()
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(px(3.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("status_bar.lsp")))
                .child(lucide_icon(Lucide::Cpu, 12., move || {
                    if indexing() {
                        color(theme().ring)
                    } else {
                        color(theme().muted_foreground)
                    }
                }))
                .child(
                    text(move || {
                        tr(if indexing() {
                            "status.indexing"
                        } else {
                            "status_bar.lsp"
                        })()
                    })
                    .text_size(px(11.5))
                    .text_color(|| theme().muted_foreground),
                ),
        )
        .child(heading("status_bar.lsp"))
        .children(servers.into_iter().map(|(name, lang)| {
            view()
                .flex_row()
                .items_center()
                .w_full()
                .px_2()
                .py_1()
                .gap_2()
                .child(text(name).flex_1().text_size(px(12.)))
                .child(
                    text(lang)
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                )
        }))
        .child(menu_divider())
        .child(
            icon_menu_action(
                Some(Lucide::RotateCw),
                tr("status_bar.lsp_restart"),
                None,
                store::restart_language_servers,
            )
            .test_id("status-lsp-restart"),
        )
}

pub(crate) fn notification_bell() -> impl IntoElement {
    let unread = computed(store::notices::unread_count);
    crate::controls::button()
        .test_id("status-notifications")
        .accessibility_label(tr("tabs.notifications"))
        .tooltip(hint_tooltip(tr("tabs.notifications")))
        .cursor_pointer()
        .on_press(|| store::select_right_stripe_tab(RightPanelTab::Notifications))
        .h(px(22.))
        .px_1p5()
        .relative()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded(px(3.))
        .hover(|s| s.bg(|| theme().accent))
        .child(lucide_icon(Lucide::Bell, 12., move || {
            if unread.get() > 0 {
                color(theme().ring)
            } else {
                color(theme().muted_foreground)
            }
        }))
        .child(when(
            move || unread.get() > 0,
            move || {
                view()
                    .test_id("status.notifications.unread")
                    .accessible(true)
                    .label(tr("interaction.unread"))
                    .pointer_events(PointerEvents::None)
                    .absolute()
                    .top(px(2.))
                    .right(px(2.))
                    .w(px(7.))
                    .h(px(7.))
                    .rounded_full()
                    .bg(|| theme().ring)
            },
        ))
        .child(when(
            move || unread.get() > 0,
            move || {
                text(move || unread.get().to_string())
                    .test_id("status.notifications.count")
                    .text_size(px(11.))
                    .text_color(|| theme().foreground)
            },
        ))
}

fn trigger(label: impl Fn() -> SharedString + 'static, id: &'static str) -> View {
    view()
        .test_id(id)
        .accessible(true)
        .focusable(true)
        .cursor_pointer()
        .h(px(24.))
        .px_1p5()
        .rounded(px(3.))
        .justify_center()
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
        .child(
            text(label)
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        )
}
fn dropdown_trigger(
    label: impl Fn() -> SharedString + 'static,
    id: &'static str,
    tip_key: &'static str,
) -> View {
    trigger(label, id)
        .flex_row()
        .items_center()
        .gap_1()
        .tooltip(hint_tooltip(tr(tip_key)))
        .child(lucide_icon(Lucide::ChevronDown, 11., || {
            color(theme().muted_foreground)
        }))
}
fn heading(key: &'static str) -> impl IntoElement {
    text(tr(key))
        .px_2()
        .py_1()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(12.))
}
fn indentation(n: u32, spaces: bool) -> SharedString {
    if spaces {
        format!("{n} {}", nsh_core::t!("navigation.spaces")).into()
    } else {
        format!("{} {n}", nsh_core::t!("navigation.tabs")).into()
    }
}

pub(crate) fn column_selection_indicator() -> impl IntoElement {
    let active = move || store::column_selection_mode();
    crate::controls::button()
        .test_id("status-column-selection")
        .accessibility_label(tr("menu.column_selection"))
        .tooltip(hint_tooltip(tr("menu.column_selection")))
        .cursor_pointer()
        .h(px(22.))
        .px_1p5()
        .flex_row()
        .items_center()
        .gap_1()
        .rounded(px(3.))
        .hover(|s| s.bg(|| theme().accent))
        .bg(move || {
            if active() {
                theme().ring
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .on_press(store::toggle_column_selection_mode)
        .child(lucide_icon(Lucide::Columns2, 12., move || {
            if active() {
                color(theme().primary_foreground)
            } else {
                color(theme().muted_foreground)
            }
        }))
        .child(when(active, || {
            text(tr("menu.column_selection"))
                .text_size(px(11.5))
                .text_color(|| theme().primary_foreground)
        }))
}

pub(crate) fn controls() -> impl IntoElement {
    when(
        super::navigation::can_open,
        // These controls host the Go to Line popover and share its lifetime.
        || {
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(when(
                    || widget_visible(StatusWidget::Language),
                    || {
                        popup_menu()
                            .placement(Placement::Top)
                            .trigger(dropdown_trigger(
                                store::active_language_label,
                                "status-language",
                                "inline.language",
                            ))
                            .child(heading("inline.language"))
                            .children(store::LANGUAGES.map(|(lang, label)| {
                                icon_menu_radio_action(
                                    move || store::active_language_label() == label,
                                    label,
                                    move || store::set_language(Some(lang)),
                                )
                            }))
                            .child(menu_divider())
                            .child(icon_menu_action(
                                Some(Lucide::Sparkles),
                                tr("inline.auto"),
                                None,
                                || store::set_language(None),
                            ))
                    },
                ))
                .child(when(
                    || widget_visible(StatusWidget::Position),
                    || {
                        super::navigation::position(
                            trigger(
                                || {
                                    let (l, c) = store::editor_cursor_pos();
                                    format!("{l}:{c}").into()
                                },
                                "status-position",
                            )
                            .role(AccessibilityRole::Button)
                            .tooltip(hint_tooltip(tr("navigation.goto"))),
                        )
                    },
                ))
                .child(when(
                    || widget_visible(StatusWidget::Ending),
                    || {
                        popup_menu()
                            .placement(Placement::Top)
                            .trigger(dropdown_trigger(
                                || format::ending().label().into(),
                                "status-ending",
                                "navigation.ending",
                            ))
                            .child(heading("navigation.ending"))
                            .children([Ending::Lf, Ending::Crlf, Ending::Cr].into_iter().map(
                                |value| {
                                    let name = match value {
                                        Ending::Lf => "navigation.lf",
                                        Ending::Crlf => "navigation.crlf",
                                        Ending::Cr => "navigation.cr",
                                    };
                                    icon_menu_radio_action(
                                        move || format::ending() == value,
                                        tr(name),
                                        move || format::set_ending(value),
                                    )
                                    .disabled(|| format::locked(store::focused_group()))
                                },
                            ))
                    },
                ))
                .child(when(
                    || widget_visible(StatusWidget::Encoding),
                    || {
                        popup_menu()
                            .placement(Placement::Top)
                            .trigger(dropdown_trigger(
                                || format::encoding().label().into(),
                                "status-encoding",
                                "navigation.encoding",
                            ))
                            .child(heading("navigation.encoding"))
                            .child(icon_menu_action(
                                Some(Lucide::Sparkles),
                                tr("inline.auto"),
                                None,
                                format::reload_auto_encoding,
                            ))
                            .child(menu_divider())
                            .child(context_submenu(
                                Some(Lucide::RefreshCw),
                                tr("navigation.reload"),
                                FileEncoding::ALL.into_iter().map(|enc| {
                                    context_menu_radio_action(
                                        move || format::encoding() == enc,
                                        enc.label(),
                                        None,
                                        || false,
                                        move || format::reload_with_encoding(enc),
                                    )
                                    .into_element()
                                }),
                            ))
                            .child(context_submenu(
                                Some(Lucide::FileCode),
                                tr("navigation.convert"),
                                FileEncoding::ALL.into_iter().map(|enc| {
                                    context_menu_radio_action(
                                        move || format::encoding() == enc,
                                        enc.label(),
                                        None,
                                        || format::locked(store::focused_group()),
                                        move || format::convert_to_encoding(enc),
                                    )
                                    .into_element()
                                }),
                            ))
                            .child(menu_divider())
                            .child(
                                icon_menu_action(
                                    Some(Lucide::FileCode),
                                    || {
                                        nsh_core::t!(if format::bom() {
                                            "navigation.remove_bom"
                                        } else {
                                            "navigation.add_bom"
                                        })
                                    },
                                    None,
                                    format::toggle_bom,
                                )
                                .disabled(|| format::locked(store::focused_group())),
                            )
                    },
                ))
                .child(when(
                    || widget_visible(StatusWidget::Indent),
                    || {
                        popup_menu()
                            .placement(Placement::Top)
                            .trigger(
                                dropdown_trigger(
                                    || {
                                        let (n, spaces) = format::indent(store::focused_group());
                                        indentation(n, spaces)
                                    },
                                    "status-indent",
                                    "navigation.indent",
                                )
                                .disabled(|| format::locked(store::focused_group()))
                                .disabled_style(|s| s.opacity(0.45)),
                            )
                            .child(heading("navigation.indent"))
                            .children(
                                [(2, true), (4, true), (2, false), (4, false)]
                                    .into_iter()
                                    .map(|(n, spaces)| {
                                        icon_menu_radio_action(
                                            move || {
                                                format::indent(store::focused_group())
                                                    == (n, spaces)
                                            },
                                            move || indentation(n, spaces),
                                            move || format::set_indent(Some((n, spaces))),
                                        )
                                        .disabled(|| format::locked(store::focused_group()))
                                    }),
                            )
                            .child(menu_divider())
                            .child(
                                icon_menu_action(
                                    Some(Lucide::SlidersHorizontal),
                                    tr("navigation.default"),
                                    None,
                                    || format::set_indent(None),
                                )
                                .disabled(|| format::locked(store::focused_group())),
                            )
                    },
                ))
                .child(column_selection_indicator())
                .child(when(
                    || format::locked(store::focused_group()),
                    || {
                        icon_button(
                            Lucide::Lock,
                            || {
                                if format::immutable() {
                                    tr("plugins.editor_readonly")()
                                } else {
                                    tr("navigation.unlock")()
                                }
                            },
                            || true,
                            format::toggle_lock,
                        )
                        .disabled(format::immutable)
                        .test_id("status-unlock")
                    },
                ))
                .child(when(
                    || !format::locked(store::focused_group()),
                    || {
                        icon_button(
                            Lucide::LockOpen,
                            tr("navigation.lock"),
                            || false,
                            format::toggle_lock,
                        )
                        .test_id("status-lock")
                    },
                ))
        },
    )
}
