//! The settings dialog owns the navigation filter. Changing pages keeps the toolchain draft.
use crate::controls::{field_frame, inline_input, item_background, lucide_icon};
use crate::i18n::{tr, tr_string};
use crate::icons::Lucide;
use crate::store::{self, SettingsPage};
use nsh_base::{button, theme};
use nsh_core::{LineHeight, prelude::*};

const PAGES: [SettingsPage; 5] = [
    SettingsPage::Appearance,
    SettingsPage::Plugins,
    SettingsPage::Toolchains,
    SettingsPage::Sdk,
    SettingsPage::Logging,
];

fn label(page: SettingsPage) -> &'static str {
    match page {
        SettingsPage::Appearance => "settings.appearance",
        SettingsPage::Plugins => "plugins.title",
        SettingsPage::Toolchains => "welcome.toolchain_title",
        SettingsPage::Sdk => "settings.sdk_manager",
        SettingsPage::Logging => "settings.logging",
    }
}

fn matches_page(page: SettingsPage, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() || nsh_core::t!(label(page)).to_lowercase().contains(&query) {
        return true;
    }
    let tags = match page {
        SettingsPage::Appearance => format!(
            "appearance theme language {} {}",
            nsh_core::t!("plugins.colors"),
            nsh_core::t!("welcome.language_title")
        ),
        SettingsPage::Plugins => format!(
            "plugin wasm {} {}",
            nsh_core::t!("plugins.install"),
            nsh_core::t!("plugins.permissions")
        ),
        SettingsPage::Toolchains => "sdk node.js ohpm hvigorw java_home hdc toolchain".to_owned(),
        SettingsPage::Sdk => "sdk manager api download mirror proxy install".to_owned(),
        SettingsPage::Logging => format!(
            "log debug info error warning {}",
            nsh_core::t!("welcome.log_level_title")
        ),
    };
    tags.to_lowercase().contains(&query)
}

fn item(page: SettingsPage) -> impl IntoElement {
    let selected = move || store::settings_page() == page;
    let icon = match page {
        SettingsPage::Appearance => Lucide::Palette,
        SettingsPage::Plugins => Lucide::Puzzle,
        SettingsPage::Toolchains => Lucide::Wrench,
        SettingsPage::Sdk => Lucide::Package,
        SettingsPage::Logging => Lucide::FileText,
    };
    let tint = move || {
        if selected() {
            theme().sidebar_primary_foreground
        } else {
            theme().sidebar_foreground
        }
    };
    button()
        .test_id(label(page))
        .selected(selected)
        .on_press(move || store::select_settings_page(page))
        .w_full()
        .h(px(34.0))
        .px_2p5()
        .gap_2()
        .flex_row()
        .items_center()
        .justify_start()
        .rounded(|| theme().radius)
        .bg(move || item_background(selected(), false))
        .hover(|s| s.bg(move || item_background(selected(), true)))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(|| theme().ring))
        .child(lucide_icon(icon, 15.0, move || color(tint())))
        .child(
            text(tr(label(page)))
                .min_w(px(0.0))
                .truncate()
                .text_size(px(13.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::MEDIUM)
                .text_color(tint),
        )
}

pub(super) fn sidebar() -> impl IntoElement {
    let query = signal(String::new());
    let mut nav = view()
        .w(px(214.0))
        .h_full()
        .flex_shrink_0()
        .flex_col()
        .gap_1()
        .px_2p5()
        .py_3()
        .bg(|| theme().sidebar)
        .border_r_1()
        .border_color(|| theme().sidebar_border)
        .child(
            field_frame()
                .w_full()
                .child(lucide_icon(Lucide::Search, 14.0, || {
                    color(theme().muted_foreground)
                }))
                .child(
                    inline_input()
                        .flex_1()
                        .test_id("settings-search")
                        .placeholder(tr_string("settings.search"))
                        .value(move || query.get())
                        .on_change(move |v: &str| {
                            query.set(v.to_owned());
                            if !matches_page(store::settings_page(), v)
                                && let Some(page) = PAGES.into_iter().find(|p| matches_page(*p, v))
                            {
                                store::select_settings_page(page);
                            }
                        }),
                ),
        )
        .child(view().h(px(4.0)));
    for page in PAGES {
        nav = nav.child(when(
            move || matches_page(page, &query.get()),
            move || item(page),
        ));
    }
    nav.child(when(
        move || !PAGES.iter().any(|p| matches_page(*p, &query.get())),
        || {
            text(tr("settings.no_results"))
                .px_2()
                .text_size(px(12.0))
                .text_color(|| theme().muted_foreground)
        },
    ))
}

pub(super) fn heading() -> impl IntoElement {
    view()
        .w_full()
        .h(px(52.0))
        .flex_shrink_0()
        .px_5()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_3()
        .border_b_1()
        .border_color(|| theme().border)
        .child(
            text(|| SharedString::from(nsh_core::t!(label(store::settings_page()))))
                .text_size(px(16.0))
                .line_height(LineHeight::Normal)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(when(
            || store::settings_page() == SettingsPage::Toolchains,
            || {
                crate::controls::secondary_icon_button(
                    Lucide::Sparkles,
                    tr("settings.auto_detect"),
                    store::detect_toolchain_draft,
                )
            },
        ))
}
