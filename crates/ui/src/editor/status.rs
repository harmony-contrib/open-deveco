//! Editor controls along the bottom edge of the workspace.
use crate::{
    controls::{
        icon_button, icon_menu_action, icon_menu_check_action, lucide_icon, menu_divider,
        popup_menu,
    },
    i18n::tr,
    icons::Lucide,
    store::{
        self,
        format::{self, Ending},
    },
};
use nsh_base::{theme, tooltip};
use nsh_core::prelude::*;

fn trigger(label: impl Fn() -> SharedString + 'static, id: &'static str) -> View {
    view()
        .test_id(id)
        .accessible(true)
        .focusable(true)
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
        .tooltip(tooltip().child(text(tr(tip_key))))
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
pub(crate) fn controls() -> impl IntoElement {
    when(
        || {
            store::active_file_path()
                .as_deref()
                .is_some_and(format::is_text)
        },
        || {
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    popup_menu()
                        .placement(Placement::Top)
                        .trigger(dropdown_trigger(
                            store::active_language_label,
                            "status-language",
                            "inline.language",
                        ))
                        .child(heading("inline.language"))
                        .children(store::LANGUAGES.map(|(lang, label)| {
                            icon_menu_check_action(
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
                        )),
                )
                .child(super::navigation::position(
                    trigger(
                        || {
                            let (l, c) = store::editor_cursor_pos();
                            format!("{l}:{c}").into()
                        },
                        "status-position",
                    )
                    .role(AccessibilityRole::Button)
                    .tooltip(tooltip().child(text(tr("navigation.goto")))),
                ))
                .child(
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
                                when(
                                    move || format::ending() != value,
                                    move || {
                                        let name = match value {
                                            Ending::Lf => "navigation.lf",
                                            Ending::Crlf => "navigation.crlf",
                                            Ending::Cr => "navigation.cr",
                                        };
                                        icon_menu_action(None, tr(name), None, move || {
                                            format::set_ending(value)
                                        })
                                        .disabled(|| format::locked(false))
                                    },
                                )
                            },
                        )),
                )
                .child(
                    popup_menu()
                        .placement(Placement::Top)
                        .trigger(dropdown_trigger(
                            || {
                                if format::bom() {
                                    "UTF-8 BOM".into()
                                } else {
                                    "UTF-8".into()
                                }
                            },
                            "status-encoding",
                            "navigation.encoding",
                        ))
                        .child(heading("navigation.encoding"))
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
                            .disabled(|| format::locked(false)),
                        ),
                )
                .child(
                    popup_menu()
                        .placement(Placement::Top)
                        .trigger(dropdown_trigger(
                            || {
                                let (n, spaces) = format::indent(false);
                                indentation(n, spaces)
                            },
                            "status-indent",
                            "navigation.indent",
                        ))
                        .child(heading("navigation.indent"))
                        .children(
                            [(2, true), (4, true), (2, false), (4, false)]
                                .into_iter()
                                .map(|(n, spaces)| {
                                    icon_menu_check_action(
                                        move || format::indent(false) == (n, spaces),
                                        move || indentation(n, spaces),
                                        move || format::set_indent(Some((n, spaces))),
                                    )
                                }),
                        )
                        .child(menu_divider())
                        .child(icon_menu_action(
                            Some(Lucide::SlidersHorizontal),
                            tr("navigation.default"),
                            None,
                            || format::set_indent(None),
                        )),
                )
                .child(when(
                    || format::locked(false),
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
                    || !format::locked(false),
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
