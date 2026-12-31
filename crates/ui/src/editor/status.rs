//! Editor controls along the bottom edge of the workspace.
use crate::{
    controls::{
        context_menu_radio_action, context_submenu_with_id, hint_tooltip, icon_button,
        icon_menu_action, icon_menu_action_detail, icon_menu_check_action, icon_menu_radio_action,
        lucide_icon, menu_divider, popup_menu,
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
use open_deveco_core::{FileEncoding, LanguageId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusWidget {
    Vcs,
    Problems,
    Lsp,
    PowerSave,
    Notifications,
    Language,
    Position,
    Ending,
    Encoding,
    Indent,
}

impl StatusWidget {
    pub(crate) const ALL: [Self; 10] = [
        Self::Vcs,
        Self::Problems,
        Self::Lsp,
        Self::PowerSave,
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
            Self::PowerSave => "status_bar.power_save",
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
                .h(move || px(crate::theme::display::status_indicator_height()))
                .w(move || px(crate::theme::display::status_indicator_height()))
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

pub(crate) fn lsp_status_control(width: Signal<Points>) -> impl IntoElement {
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
                .h(move || px(crate::theme::display::status_indicator_height()))
                .px_1()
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
                .child(when(
                    move || width.get() >= px(700.),
                    move || {
                        text(move || {
                            tr(if indexing() {
                                "status.indexing"
                            } else {
                                "status_bar.lsp"
                            })()
                        })
                        .text_size(px(11.5))
                        .text_color(|| theme().muted_foreground)
                    },
                )),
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

pub(crate) fn power_save_indicator() -> impl IntoElement {
    popup_menu()
        .placement(Placement::Top)
        .trigger(
            view()
                .test_id("status-power-save")
                .accessible(true)
                .focusable(true)
                .cursor_pointer()
                .h(move || px(crate::theme::display::status_indicator_height()))
                .px_1()
                .flex_row()
                .items_center()
                .gap_1()
                .rounded(px(3.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(hint_tooltip(tr("power_save.detail")))
                .child(lucide_icon(Lucide::Leaf, 12., || color(theme().ring)))
                .child(
                    text(tr("status_bar.power_save"))
                        .text_size(px(11.5))
                        .text_color(|| theme().foreground),
                ),
        )
        .child(heading("power_save.title"))
        .child(
            text(tr("power_save.detail"))
                .px_2()
                .py_1()
                .max_w(px(320.))
                .whitespace_normal()
                .line_height(nsh_core::LineHeight::Normal)
                .text_size(px(12.))
                .text_color(|| theme().muted_foreground),
        )
        .child(menu_divider())
        .child(
            icon_menu_check_action(
                store::power_save_mode,
                tr("menu.power_save"),
                store::toggle_power_save_mode,
            )
            .test_id("status-power-save-toggle"),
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
        .h(move || px(crate::theme::display::status_indicator_height()))
        .px_1()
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
        .h(move || px(crate::theme::display::status_item_height()))
        .px_1()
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
        .tooltip(hint_tooltip(tr(tip_key)))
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
fn indent_source_line() -> SharedString {
    let source = nsh_core::t!(
        format::indent_resolution(store::focused_group())
            .source
            .key()
    );
    nsh_core::t!("navigation.indent_source", source = source).into()
}
fn style_language_label(language: LanguageId) -> String {
    let key = match language {
        LanguageId::ArkTs => "editor_options.arkts",
        LanguageId::TypeScript => "editor_options.typescript",
        LanguageId::Json5 => "editor_options.json5",
        LanguageId::Cpp => "editor_options.cpp",
        LanguageId::Hml => "editor_options.xml",
        LanguageId::Css => "editor_options.css",
        _ => "editor_options.arkts",
    };
    nsh_core::t!(key)
}
fn configure_indents_label() -> SharedString {
    format::active_style_language()
        .map(|language| {
            nsh_core::t!(
                "navigation.configure_indents",
                language = style_language_label(language)
            )
            .into()
        })
        .unwrap_or_default()
}
fn configure_indents_hint() -> SharedString {
    format::active_style_language()
        .map(|language| {
            nsh_core::t!(
                "navigation.configure_indents_hint",
                language = style_language_label(language)
            )
            .into()
        })
        .unwrap_or_default()
}

fn bom_intrinsic_label() -> SharedString {
    nsh_core::t!(
        "navigation.bom_intrinsic",
        encoding = format::encoding().label()
    )
    .into()
}
fn bom_unsupported_label() -> SharedString {
    nsh_core::t!(
        "navigation.bom_unsupported",
        encoding = format::encoding().label()
    )
    .into()
}
fn encoding_menu() -> impl IntoElement {
    popup_menu()
        .placement(Placement::Top)
        .trigger(dropdown_trigger(
            || format::encoding().label().into(),
            "status-encoding",
            "navigation.encoding",
        ))
        .child(heading("navigation.encoding"))
        .child(
            icon_menu_action(
                Some(Lucide::Sparkles),
                tr("navigation.detect_encoding"),
                None,
                format::reload_auto_encoding,
            )
            .test_id("status-encoding-detect"),
        )
        .child(menu_divider())
        .child(context_submenu_with_id(
            "status-encoding-reload",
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
        .child(context_submenu_with_id(
            "status-encoding-convert",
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
        .child(when(
            || {
                matches!(
                    format::bom_state(),
                    format::BomState::Optional { present: true }
                )
            },
            || {
                icon_menu_action(
                    Some(Lucide::FileCode),
                    tr("navigation.remove_bom"),
                    None,
                    format::toggle_bom,
                )
                .test_id("status-bom-remove")
                .disabled(|| format::locked(store::focused_group()))
            },
        ))
        .child(when(
            || {
                matches!(
                    format::bom_state(),
                    format::BomState::Optional { present: false }
                )
            },
            || {
                icon_menu_action(
                    Some(Lucide::FileCode),
                    tr("navigation.add_bom"),
                    None,
                    format::toggle_bom,
                )
                .test_id("status-bom-add")
                .disabled(|| format::locked(store::focused_group()))
            },
        ))
        .child(when(
            || matches!(format::bom_state(), format::BomState::Intrinsic),
            || {
                icon_menu_action(Some(Lucide::FileCode), bom_intrinsic_label, None, || {})
                    .test_id("status-bom-intrinsic")
                    .disabled(|| true)
            },
        ))
        .child(when(
            || matches!(format::bom_state(), format::BomState::Unsupported),
            || {
                icon_menu_action(Some(Lucide::FileCode), bom_unsupported_label, None, || {})
                    .test_id("status-bom-unsupported")
                    .disabled(|| true)
            },
        ))
}

fn ending_menu() -> impl IntoElement {
    popup_menu()
        .placement(Placement::Top)
        .trigger(dropdown_trigger(
            || format::ending().label().into(),
            "status-ending",
            "navigation.ending",
        ))
        .child(heading("navigation.ending"))
        .children(Ending::ALL.into_iter().map(|value| {
            let name = match value {
                Ending::Lf => "navigation.lf",
                Ending::Crlf => "navigation.crlf",
                Ending::Cr => "navigation.cr",
            };
            when(
                move || format::ending() != value,
                move || {
                    icon_menu_radio_action(
                        move || format::ending() == value,
                        tr(name),
                        move || format::set_ending(value),
                    )
                    .disabled(|| format::locked(store::focused_group()))
                },
            )
        }))
        .child(when(format::ending_overridden, || {
            view().flex_col().child(menu_divider()).child(
                icon_menu_action_detail(
                    Some(Lucide::SlidersHorizontal),
                    tr("navigation.ending_auto"),
                    tr("navigation.ending_auto_hint"),
                    format::reset_ending,
                )
                .test_id("status-ending-auto")
                .disabled(|| format::locked(store::focused_group())),
            )
        }))
}

pub(crate) fn column_selection_indicator() -> impl IntoElement {
    let active = move || store::column_selection_mode();
    crate::controls::button()
        .test_id("status-column-selection")
        .accessibility_label(tr("menu.column_selection"))
        .tooltip(hint_tooltip(tr("menu.column_selection")))
        .cursor_pointer()
        .h(move || px(crate::theme::display::status_indicator_height()))
        .px_1()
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
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .child(crate::plugins::status_bar_widgets(Some(
            open_deveco_core::plugin::ui::StatusBarAlignment::Right,
        )))
        .child(when(
            super::navigation::can_open,
            // These controls host the Go to Line popover and share its lifetime.
            || {
                view()
                    .flex_row()
                    .items_center()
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
                                .children(store::SYNTAX_LANGUAGES.map(|(syntax_id, label)| {
                                    icon_menu_radio_action(
                                        move || store::active_language_label() == label,
                                        label,
                                        move || store::set_language_mode(Some(syntax_id)),
                                    )
                                }))
                                .child(menu_divider())
                                .child(icon_menu_action(
                                    Some(Lucide::Sparkles),
                                    tr("inline.auto"),
                                    None,
                                    || store::set_language_mode(None),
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
                    .child(when(|| widget_visible(StatusWidget::Ending), ending_menu))
                    .child(when(
                        || widget_visible(StatusWidget::Encoding),
                        encoding_menu,
                    ))
                    .child(when(
                        || widget_visible(StatusWidget::Indent),
                        || {
                            popup_menu()
                                .placement(Placement::Top)
                                .trigger(
                                    dropdown_trigger(
                                        || {
                                            let (n, spaces) =
                                                format::indent(store::focused_group());
                                            indentation(n, spaces)
                                        },
                                        "status-indent",
                                        "navigation.indent",
                                    )
                                    .disabled(|| format::locked(store::focused_group()))
                                    .disabled_style(|s| s.opacity(0.45)),
                                )
                                .child(heading("navigation.indent"))
                                .child(
                                    view()
                                        .test_id("status-indent-info")
                                        .flex_col()
                                        .gap_0p5()
                                        .px_2()
                                        .pb_1()
                                        .child(
                                            text(indent_source_line)
                                                .text_size(px(11.5))
                                                .line_height(nsh_core::LineHeight::Normal)
                                                .whitespace_normal()
                                                .text_color(|| theme().muted_foreground),
                                        )
                                        .child(
                                            text(tr("navigation.indent_priority"))
                                                .text_size(px(11.0))
                                                .line_height(nsh_core::LineHeight::Normal)
                                                .whitespace_normal()
                                                .text_color(|| theme().muted_foreground),
                                        ),
                                )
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
                                .child(when(
                                    move || format::active_style_language().is_some(),
                                    move || {
                                        icon_menu_action_detail(
                                            Some(Lucide::Settings),
                                            configure_indents_label,
                                            configure_indents_hint,
                                            format::open_code_style_settings,
                                        )
                                        .test_id("status-indent-configure")
                                    },
                                ))
                                .child(
                                    icon_menu_action_detail(
                                        Some(Lucide::SlidersHorizontal),
                                        tr("navigation.default"),
                                        tr("navigation.default_hint"),
                                        || format::set_indent(None),
                                    )
                                    .test_id("status-indent-default")
                                    .disabled(|| format::locked(store::focused_group())),
                                )
                                .child(icon_menu_action(
                                    Some(Lucide::Sparkles),
                                    || {
                                        nsh_core::t!(if format::detect_indent_enabled() {
                                            "navigation.indent_detect_disable"
                                        } else {
                                            "navigation.indent_detect_enable"
                                        })
                                    },
                                    None,
                                    format::toggle_detect_indent,
                                ))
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
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    use open_deveco_core::{LanguageId, ThemeMode, ThemeSettings};
    use std::{sync::Arc, time::Duration};

    struct ServicesRestore(open_deveco_core::AppServices);
    impl Drop for ServicesRestore {
        fn drop(&mut self) {
            crate::services::set_app_services(self.0.clone());
        }
    }

    fn seed_multilang_files() {
        let entries = [
            (
                "script.py",
                LanguageId::PlainText,
                "def greet():\n    return 42\n",
            ),
            ("README.md", LanguageId::PlainText, "# Heading\n\nbody\n"),
            (
                "app.js",
                LanguageId::TypeScript,
                "function run() { return 1; }\n",
            ),
            (
                "service.idl",
                LanguageId::Idl,
                "interface Sample {\n  void ping();\n}\n",
            ),
            ("api.taihe", LanguageId::Taihe, "function calc(): void;\n"),
            (
                "notes.txt",
                LanguageId::PlainText,
                "def greet():\n    pass\n",
            ),
        ];
        store::test_seed_language_files(&entries);
    }

    fn language_status_harness(dark: bool) -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::theme::preview(
            ThemeSettings {
                mode: if dark {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                },
                ..Default::default()
            },
            None,
        );
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        seed_multilang_files();
        crate::workbench::bind(false);
        let tab_names = [
            "script.py",
            "README.md",
            "app.js",
            "service.idl",
            "api.taihe",
            "notes.txt",
        ];
        view()
            .size_full()
            .flex_col()
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .children(tab_names.into_iter().enumerate().map(|(idx, name)| {
                        crate::controls::secondary_button(name, move || store::select_file(idx))
                    }))
                    .child(crate::controls::secondary_button("Refresh Plugins", || {
                        store::refresh_plugin_languages();
                    })),
            )
            .child(text(|| {
                format!("Syntax {}", store::pane_language(store::GroupId::PRIMARY))
            }))
            .child(crate::editor::editor_pane())
            .child(controls())
    }

    #[component]
    fn LightLanguageStatusHarness() -> impl IntoElement {
        language_status_harness(false)
    }

    #[component]
    fn DarkLanguageStatusHarness() -> impl IntoElement {
        language_status_harness(true)
    }

    fn wait_syntax_colors_differ(
        app: &mut Headless,
        keyword_sel: &str,
        ident_sel: &str,
    ) -> Result<(), String> {
        let mut last = String::new();
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            app.settle();
            if let (Ok(kw), Ok(ident)) = (
                app.screen().span_style(keyword_sel),
                app.screen().span_style(ident_sel),
            ) {
                last = format!("kw={:?} ident={:?}", kw.color, ident.color);
                if kw.color != ident.color {
                    return Ok(());
                }
            }
        }
        Err(format!(
            "expected distinct highlight colors for {keyword_sel} vs {ident_sel}: {last}"
        ))
    }

    fn wait_syntax_colors_equal(
        app: &mut Headless,
        keyword_sel: &str,
        ident_sel: &str,
    ) -> Result<(), String> {
        let mut last = String::new();
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            app.settle();
            if let (Ok(kw), Ok(ident)) = (
                app.screen().span_style(keyword_sel),
                app.screen().span_style(ident_sel),
            ) {
                last = format!("kw={:?} ident={:?}", kw.color, ident.color);
                if kw.color == ident.color {
                    return Ok(());
                }
            }
        }
        Err(format!(
            "expected plain text colors for {keyword_sel} vs {ident_sel}: {last}"
        ))
    }

    fn radio_checked(app: &Headless, label: &str) -> Result<Option<bool>, String> {
        let node = app
            .screen()
            .accessibility(Some(&format!("role:menuitemradio[{label}]")))?;
        Ok(node
            .and_then(|n| n.checked)
            .map(|c| c == nsh_core::Checked::True))
    }

    fn assert_status_and_radio(app: &mut Headless, expected: &str) -> Result<(), String> {
        app.wait_for(&format!("Syntax {}", expected_syntax(expected)))?;
        app.wait_for(&format!("id:status-language >> text:{expected}"))?;
        let trigger = app
            .screen()
            .accessibility(Some("id:status-language"))?
            .map(|n| n.name)
            .unwrap_or_default();
        assert_eq!(trigger, expected, "status trigger label");
        app.press("id:status-language")?;
        app.wait_for("Language mode")?;
        assert_eq!(
            radio_checked(app, expected)?,
            Some(true),
            "expected {expected} radio item to be checked"
        );
        if expected != "Plain" {
            assert_eq!(
                radio_checked(app, "Plain")?,
                Some(false),
                "expected Plain radio item NOT to be checked when {expected} is active"
            );
        }
        if expected != "IDL" {
            assert_eq!(
                radio_checked(app, "IDL")?,
                Some(false),
                "expected IDL radio item NOT to be checked when {expected} is active"
            );
        }
        app.press_key("escape")?;
        app.wait_for_gone("Language mode", Duration::from_secs(1))?;
        Ok(())
    }

    fn expected_syntax(label: &str) -> &'static str {
        match label {
            "Python" => "python",
            "Markdown" => "markdown",
            "JavaScript" => "javascript",
            "IDL" => "idl",
            "Taihe" => "taihe",
            _ => "plaintext",
        }
    }

    fn run_language_sync_check(root: nsh_engine::Root) -> Result<(), String> {
        let original = crate::services::app_services();
        let _restore = ServicesRestore(original.clone());
        let mut services = original.clone();
        services.syntax = Arc::new(open_deveco_syntax::SyntaxManager::new(
            services.plugins.clone(),
        ));
        crate::services::set_app_services(services);

        let mut cfg = nsh_engine::EngineConfig::new(root);
        cfg.viewport = nsh_engine::Size::new(px(1024.), px(820.));
        cfg.environment.os = nsh_core::platform::Os::Linux;
        let mut app = Headless::start(cfg).unwrap();

        // 1. Auto-detected .py shows Python (NOT Plain) and highlights Python syntax.
        app.wait_for("text:/greet/")?;
        assert_status_and_radio(&mut app, "Python")?;
        wait_syntax_colors_differ(&mut app, "text:def", "text:greet")?;

        // 2. Auto-detected .md, .js, .idl, .taihe, .txt sync label, checkmark, and syntax mode.
        app.press("README.md")?;
        assert_status_and_radio(&mut app, "Markdown")?;

        app.press("app.js")?;
        assert_status_and_radio(&mut app, "JavaScript")?;

        app.press("api.taihe")?;
        assert_status_and_radio(&mut app, "Taihe")?;

        app.press("notes.txt")?;
        assert_status_and_radio(&mut app, "Plain")?;
        wait_syntax_colors_equal(&mut app, "text:def", "text:greet")?;

        app.press("service.idl")?;
        app.wait_for("text:/Sample/")?;
        assert_status_and_radio(&mut app, "IDL")?;
        wait_syntax_colors_differ(&mut app, "text:interface", "text:Sample")?;

        // 3. Explicitly switch service.idl to Plain: label, checkmark, and highlighting turn off.
        app.press("id:status-language")?;
        app.wait_for("Language mode")?;
        app.press("Plain")?;
        app.wait_for("Syntax plaintext")?;
        wait_syntax_colors_equal(&mut app, "text:interface", "text:Sample")?;
        assert_status_and_radio(&mut app, "Plain")?;

        // Refreshing plugin languages must preserve explicit Plain override.
        app.press("Refresh Plugins")?;
        assert_status_and_radio(&mut app, "Plain")?;

        // 4. Switching between overridden .idl (Plain) and Auto .py (Python) syncs everything.
        app.press("script.py")?;
        app.wait_for("text:/greet/")?;
        assert_status_and_radio(&mut app, "Python")?;
        wait_syntax_colors_differ(&mut app, "text:def", "text:greet")?;

        app.press("service.idl")?;
        app.wait_for("text:/Sample/")?;
        assert_status_and_radio(&mut app, "Plain")?;
        wait_syntax_colors_equal(&mut app, "text:interface", "text:Sample")?;

        // 5. Restoring Detect from file name restores IDL highlighting, label, and checkmark.
        app.press("id:status-language")?;
        app.wait_for("Language mode")?;
        app.press("Detect from file name")?;
        app.wait_for("Syntax idl")?;
        wait_syntax_colors_differ(&mut app, "text:interface", "text:Sample")?;
        assert_status_and_radio(&mut app, "IDL")?;

        // 6. Explicitly override .py to Plain and restore back to Python from menu.
        app.press("script.py")?;
        app.wait_for("text:/greet/")?;
        app.press("id:status-language")?;
        app.wait_for("Language mode")?;
        app.press("Plain")?;
        app.wait_for("Syntax plaintext")?;
        wait_syntax_colors_equal(&mut app, "text:def", "text:greet")?;
        assert_status_and_radio(&mut app, "Plain")?;

        app.press("id:status-language")?;
        app.wait_for("Language mode")?;
        app.press("Python")?;
        app.wait_for("Syntax python")?;
        wait_syntax_colors_differ(&mut app, "text:def", "text:greet")?;
        assert_status_and_radio(&mut app, "Python")?;
        Ok(())
    }

    #[test]
    fn status_language_syncs_light_theme() -> Result<(), String> {
        run_language_sync_check(nsh_testing::windowed_root::<LightLanguageStatusHarness>())
    }

    #[test]
    fn status_language_syncs_dark_theme() -> Result<(), String> {
        run_language_sync_check(nsh_testing::windowed_root::<DarkLanguageStatusHarness>())
    }

    #[component]
    fn IndentDetectionHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        store::test_seed_language_files(&[
            (
                "four.ets",
                LanguageId::ArkTs,
                "class A {\n    fun f() {\n        return;\n    }\n}\n",
            ),
            (
                "tabs.ets",
                LanguageId::ArkTs,
                "class B {\n\tfun g() {\n\t\treturn;\n\t}\n}\n",
            ),
            ("sparse.ets", LanguageId::ArkTs, "single line\n"),
        ]);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                view().flex_row().gap_1().children(
                    [
                        ("four.ets", "indent-file-0"),
                        ("tabs.ets", "indent-file-1"),
                        ("sparse.ets", "indent-file-2"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (name, id))| {
                        crate::controls::secondary_button(name, move || store::select_file(idx))
                            .test_id(id)
                    }),
                ),
            )
            .child(crate::editor::editor_pane())
            .child(crate::editor::status::controls())
    }

    #[test]
    fn status_indent_detects_content_and_toggles_detection() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<IndentDetectionHarness>());
        config.viewport = nsh_engine::Size::new(px(1024.), px(720.));
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = Headless::start(config).unwrap();
        let timeout = Duration::from_secs(1);

        app.wait_for("id:status-indent >> 4 spaces")?;
        app.press("id:status-indent")?;
        app.wait_for("Active source: Detected from file content")?;
        app.wait_for(
            "Priority: file override > language/global settings > EditorConfig > detected indent > default",
        )?;
        app.wait_for("Disable Indents Detection")?;
        app.press_key("escape")?;
        app.wait_for_gone("Disable Indents Detection", timeout)?;

        // A manual file value is keyed to that file and survives switching tabs.
        app.press("id:status-indent")?;
        app.press("2 spaces")?;
        app.wait_for("id:status-indent >> 2 spaces")?;
        app.press("id:indent-file-1")?;
        app.wait_for("id:status-indent >> Tab width 2")?;
        app.press("id:status-indent")?;
        app.wait_for("Active source: Detected from file content")?;
        app.press_key("escape")?;
        app.wait_for_gone("Active source: Detected from file content", timeout)?;
        app.press("id:indent-file-0")?;
        app.wait_for("id:status-indent >> 2 spaces")?;

        // Use Editor Settings clears the file value and returns to detected indentation.
        app.press("id:status-indent")?;
        app.wait_for("Active source: File override")?;
        app.press("Use Editor Settings")?;
        app.wait_for("id:status-indent >> 4 spaces")?;
        app.press("id:status-indent")?;
        app.wait_for("Active source: Detected from file content")?;
        app.press("Disable Indents Detection")?;
        app.wait_for("id:status-indent >> 2 spaces")?;

        app.press("id:status-indent")?;
        app.wait_for("Active source: Default")?;
        app.wait_for("Enable Indents Detection")?;
        app.press_key("escape")?;
        app.wait_for_gone("Enable Indents Detection", timeout)?;

        app.press("id:indent-file-1")?;
        app.wait_for("id:status-indent >> 2 spaces")?;
        app.press("id:status-indent")?;
        app.press("Enable Indents Detection")?;
        app.wait_for("id:status-indent >> Tab width 2")?;

        app.press("id:indent-file-2")?;
        app.wait_for("id:status-indent >> 2 spaces")?;
        app.press("id:status-indent")?;
        app.wait_for("Active source: Default")?;
        Ok(())
    }

    #[component]
    fn EndingMenuHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        store::test_seed_language_files(&[
            ("lf.txt", LanguageId::PlainText, "first\nsecond\n"),
            ("crlf.txt", LanguageId::PlainText, "first\r\nsecond\r\n"),
            ("cr.txt", LanguageId::PlainText, "first\rsecond\r"),
            ("single.txt", LanguageId::PlainText, "single"),
        ]);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(ending_menu())
            .child(
                view()
                    .flex_row()
                    .gap_1()
                    .child(
                        crate::controls::secondary_button("lf", || store::select_file(0))
                            .test_id("test-ending-file-0"),
                    )
                    .child(
                        crate::controls::secondary_button("crlf", || store::select_file(1))
                            .test_id("test-ending-file-1"),
                    )
                    .child(
                        crate::controls::secondary_button("cr", || store::select_file(2))
                            .test_id("test-ending-file-2"),
                    )
                    .child(
                        crate::controls::secondary_button("single", || store::select_file(3))
                            .test_id("test-ending-file-3"),
                    ),
            )
            .child(
                crate::controls::secondary_button("Toggle Lock", format::toggle_lock)
                    .test_id("test-ending-lock"),
            )
            .child(
                crate::controls::secondary_button("No-op Ending", || {
                    format::set_ending(format::ending());
                })
                .test_id("test-ending-noop"),
            )
            .child(text(|| format!("Ending {}", format::ending().label())))
            .child(text(|| {
                format!("Overridden {}", format::ending_overridden())
            }))
            .child(text(|| {
                format!("Locked {}", format::locked(store::focused_group()))
            }))
            .child(text(|| {
                format!("Content {:?}", store::active_content().as_str())
            }))
            .child(text(|| {
                let dirty = store::active_file_index().is_some_and(store::is_tab_dirty);
                format!("Dirty {dirty}")
            }))
    }

    fn start_ending_app() -> Headless {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EndingMenuHarness>());
        config.viewport = nsh_engine::Size::new(px(1024.), px(720.));
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = Headless::start(config).expect("ending menu harness");
        app.wait_for("id:test-ending-noop")
            .expect("ending menu harness renders");
        app
    }

    #[test]
    fn ending_menu_hides_current_format_and_confirms_first_actionable_target() -> Result<(), String>
    {
        let mut app = start_ending_app();
        let cases = [
            (
                0usize,
                "LF",
                "CRLF",
                "CR",
                r#"Content "first\r\nsecond\r\n""#,
            ),
            (1, "CRLF", "LF", "CR", r#"Content "first\nsecond\n""#),
            (2, "CR", "LF", "CRLF", r#"Content "first\nsecond\n""#),
        ];
        for (idx, current, target, other, content) in cases {
            app.press(&format!("id:test-ending-file-{idx}"))?;
            app.wait_for(&format!("Ending {current}"))?;
            app.wait_for("Overridden false")?;

            app.press_key("tab")?;
            app.press_key("down")?;
            app.wait_for(&format!("role:menuitemradio[/^{target} - /]"))?;
            assert!(
                !app.screen()
                    .matches(&format!("role:menuitemradio[/^{current} - /]"))?,
                "{current} must not be listed as a conversion target"
            );
            assert!(
                app.screen()
                    .matches(&format!("role:menuitemradio[/^{other} - /]"))?,
                "{other} should remain an actionable target"
            );
            assert_eq!(app.screen().count("role:menuitemradio")?, 2);

            app.press_key("enter")?;
            app.wait_for(&format!("Ending {target}"))?;
            app.wait_for("Overridden true")?;
            app.wait_for(content)?;
        }
        Ok(())
    }

    #[test]
    fn ending_menu_keyboard_moves_among_actionable_targets_and_cancel_preserves_state()
    -> Result<(), String> {
        let mut app = start_ending_app();
        app.press("id:test-ending-file-0")?;
        app.wait_for("Ending LF")?;
        app.press_key("tab")?;
        app.press_key("down")?;
        app.wait_for("role:menuitemradio[/^CRLF - /]")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("Ending CR")?;
        app.wait_for("Overridden true")?;
        app.wait_for(r#"Content "first\rsecond\r""#)?;

        app.press("id:test-ending-file-1")?;
        app.wait_for("Ending CRLF")?;
        app.wait_for("Overridden false")?;
        app.wait_for("Dirty false")?;
        app.press_key("tab")?;
        app.press_key("down")?;
        app.wait_for("role:menuitemradio[/^LF - /]")?;
        app.press_key("escape")?;
        app.wait_for_gone("role:menuitemradio[/^LF - /]", Duration::from_secs(1))?;
        app.wait_for("Ending CRLF")?;
        app.wait_for("Overridden false")?;
        app.wait_for("Dirty false")?;
        app.wait_for(r#"Content "first\r\nsecond\r\n""#)?;
        Ok(())
    }

    #[test]
    fn ending_menu_locked_file_blocks_conversion_and_automatic_restore() -> Result<(), String> {
        let mut app = start_ending_app();
        app.press("id:test-ending-lock")?;
        app.wait_for("Locked true")?;
        app.press_key("tab")?;
        app.press_key("down")?;
        app.wait_for("role:menuitemradio[/^CRLF - /]")?;
        assert!(!app.screen().enabled("role:menuitemradio[/^CRLF - /]")?);
        assert!(!app.screen().enabled("role:menuitemradio[/^CR - /]")?);
        assert!(!app.screen().matches("role:menuitemradio[/^LF - /]")?);
        app.press_key("enter")?;
        app.wait_for("Ending LF")?;
        app.wait_for("Overridden false")?;
        app.wait_for("Dirty false")?;
        app.press_key("escape")?;
        app.wait_for_gone("role:menuitemradio[/^CRLF - /]", Duration::from_secs(1))?;

        app.press("id:test-ending-lock")?;
        app.wait_for("Locked false")?;
        app.press_key("tab")?;
        app.press_key("down")?;
        app.wait_for("role:menuitemradio[/^CRLF - /]")?;
        app.press_key("enter")?;
        app.wait_for("Ending CRLF")?;
        app.wait_for("Overridden true")?;

        app.press("id:test-ending-lock")?;
        app.wait_for("Locked true")?;
        app.press_key("tab")?;
        app.press_key("down")?;
        app.wait_for("id:status-ending-auto")?;
        assert!(!app.screen().enabled("id:status-ending-auto")?);
        app.press_key("escape")?;
        app.wait_for_gone("id:status-ending-auto", Duration::from_secs(1))?;
        app.wait_for("Ending CRLF")?;
        app.wait_for("Overridden true")?;
        Ok(())
    }

    #[test]
    fn ending_menu_noop_conversion_never_records_override_or_dirty_state() -> Result<(), String> {
        let mut app = start_ending_app();
        for (idx, ending, content) in [
            (0usize, "LF", r#"Content "first\nsecond\n""#),
            (1, "CRLF", r#"Content "first\r\nsecond\r\n""#),
            (2, "CR", r#"Content "first\rsecond\r""#),
        ] {
            app.press(&format!("id:test-ending-file-{idx}"))?;
            app.wait_for(&format!("Ending {ending}"))?;
            app.wait_for("Overridden false")?;
            app.wait_for("Dirty false")?;
            app.press("id:test-ending-noop")?;
            app.wait_for("Overridden false")?;
            app.wait_for("Dirty false")?;
            app.wait_for(content)?;
        }
        Ok(())
    }

    #[test]
    fn ending_override_persists_per_file_and_automatic_restore_clears_it() -> Result<(), String> {
        let mut app = start_ending_app();
        app.press("id:test-ending-file-3")?;
        app.wait_for("Ending LF")?;
        app.wait_for("Overridden false")?;
        app.wait_for(r#"Content "single""#)?;
        app.press("id:status-ending")?;
        app.wait_for("role:menuitemradio[/^CRLF - /]")?;
        assert!(!app.screen().matches("role:menuitemradio[/^LF - /]")?);
        assert!(!app.screen().matches("id:status-ending-auto")?);
        app.press("role:menuitemradio[/^CRLF - /]")?;
        app.wait_for("Ending CRLF")?;
        app.wait_for("Overridden true")?;
        app.wait_for(r#"Content "single""#)?;
        app.wait_for("Dirty false")?;

        app.press("id:status-ending")?;
        app.wait_for("id:status-ending-auto")?;
        app.press("id:status-ending-auto")?;
        app.wait_for("Ending LF")?;
        app.wait_for("Overridden false")?;
        app.wait_for_gone("id:status-ending-auto", Duration::from_secs(1))?;
        app.press("id:status-ending")?;
        app.wait_for("role:menuitemradio[/^CRLF - /]")?;
        assert!(!app.screen().matches("id:status-ending-auto")?);
        app.press_key("escape")?;
        app.wait_for_gone("role:menuitemradio[/^CRLF - /]", Duration::from_secs(1))?;

        app.press("id:test-ending-file-0")?;
        app.wait_for("Ending LF")?;
        app.press("id:status-ending")?;
        app.press("role:menuitemradio[/^CRLF - /]")?;
        app.wait_for("Ending CRLF")?;
        app.wait_for("Overridden true")?;
        app.press("id:test-ending-file-1")?;
        app.wait_for("Ending CRLF")?;
        app.press("id:status-ending")?;
        app.press("role:menuitemradio[/^CR - /]")?;
        app.wait_for("Ending CR")?;
        app.wait_for("Overridden true")?;
        app.press("id:test-ending-file-0")?;
        app.wait_for("Ending CRLF")?;
        app.wait_for("Overridden true")?;
        app.press("id:test-ending-file-1")?;
        app.wait_for("Ending CR")?;
        app.wait_for("Overridden true")?;
        Ok(())
    }

    #[component]
    fn EncodingBomMenuHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::highlighter::register_ide_languages();
        store::test_seed_language_files(&[("bom.txt", LanguageId::PlainText, "alpha\nbeta\n")]);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(encoding_menu())
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        crate::controls::secondary_button("GBK", || {
                            format::convert_to_encoding(FileEncoding::Gbk);
                        })
                        .test_id("bom-menu-gbk"),
                    )
                    .child(
                        crate::controls::secondary_button("ISO", || {
                            format::convert_to_encoding(FileEncoding::Iso88591);
                        })
                        .test_id("bom-menu-iso"),
                    )
                    .child(
                        crate::controls::secondary_button("UTF16LE", || {
                            format::convert_to_encoding(FileEncoding::Utf16Le);
                        })
                        .test_id("bom-menu-utf16le"),
                    )
                    .child(
                        crate::controls::secondary_button("UTF16BE", || {
                            format::convert_to_encoding(FileEncoding::Utf16Be);
                        })
                        .test_id("bom-menu-utf16be"),
                    )
                    .child(
                        crate::controls::secondary_button("UTF8", || {
                            format::convert_to_encoding(FileEncoding::Utf8);
                        })
                        .test_id("bom-menu-utf8"),
                    ),
            )
            .child(text(|| format!("Encoding {}", format::encoding().label())))
            .child(text(|| format!("BomState {:?}", format::bom_state())))
    }

    #[test]
    fn encoding_bom_menu_matches_encoding_capabilities() -> Result<(), String> {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<EncodingBomMenuHarness>());
        config.viewport = nsh_engine::Size::new(px(1024.), px(720.));
        config.environment.os = nsh_core::platform::Os::Linux;
        let mut app = Headless::start(config).expect("encoding bom menu harness");
        let gone = Duration::from_secs(1);
        app.wait_for("Encoding UTF-8")?;

        // UTF-8 offers Add BOM; UTF-8 BOM offers Remove BOM.
        app.press("id:status-encoding")?;
        app.wait_for("id:status-bom-add")?;
        app.wait_for("Add BOM")?;
        assert!(!app.screen().matches("id:status-bom-remove")?);
        assert!(!app.screen().matches("id:status-bom-intrinsic")?);
        assert!(!app.screen().matches("id:status-bom-unsupported")?);
        app.press("id:status-bom-add")?;
        app.wait_for("Encoding UTF-8 BOM")?;

        app.press("id:status-encoding")?;
        app.wait_for("id:status-bom-remove")?;
        app.wait_for("Remove BOM")?;
        assert!(!app.screen().matches("id:status-bom-add")?);
        app.press("id:status-bom-remove")?;
        app.wait_for("Encoding UTF-8")?;

        // GBK and ISO-8859-1 have no BOM action and never switch to UTF-8 BOM.
        for (button, label) in [
            ("id:bom-menu-gbk", "GBK"),
            ("id:bom-menu-iso", "ISO-8859-1"),
        ] {
            app.press(button)?;
            app.wait_for(&format!("Encoding {label}"))?;
            app.press("id:status-encoding")?;
            app.wait_for("id:status-bom-unsupported")?;
            app.wait_for(&format!("BOM is not supported by {label}"))?;
            assert!(!app.screen().enabled("id:status-bom-unsupported")?);
            assert!(!app.screen().matches("id:status-bom-add")?);
            assert!(!app.screen().matches("id:status-bom-remove")?);
            app.press_key("escape")?;
            app.wait_for_gone("id:status-bom-unsupported", gone)?;
            app.wait_for(&format!("Encoding {label}"))?;
        }

        // UTF-16 LE/BE write their byte order mark intrinsically.
        for (button, label) in [
            ("id:bom-menu-utf16le", "UTF-16 LE"),
            ("id:bom-menu-utf16be", "UTF-16 BE"),
        ] {
            app.press(button)?;
            app.wait_for(&format!("Encoding {label}"))?;
            app.press("id:status-encoding")?;
            app.wait_for("id:status-bom-intrinsic")?;
            app.wait_for(&format!("{label} always includes a BOM"))?;
            assert!(!app.screen().enabled("id:status-bom-intrinsic")?);
            assert!(!app.screen().matches("id:status-bom-add")?);
            assert!(!app.screen().matches("id:status-bom-remove")?);
            app.press_key("escape")?;
            app.wait_for_gone("id:status-bom-intrinsic", gone)?;
            app.wait_for(&format!("Encoding {label}"))?;
        }

        app.press("id:bom-menu-utf8")?;
        app.wait_for("Encoding UTF-8")?;
        Ok(())
    }
}
