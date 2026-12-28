//! Shared controls for Welcome > Customize and Preferences > Appearance.
use super::preferences as prefs;
use crate::{
    controls::{
        icon_menu, icon_menu_action, icon_menu_check_action_with_shortcut, icon_menu_radio_action,
        lucide_icon, menu_divider, option_checkbox, popup_menu,
    },
    i18n::tr,
    icons::Lucide,
    plugins, store,
};
use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;
use open_deveco_core::{ColorScheme, ThemeMode, ThemeSettings};

pub(super) fn current(settings: bool) -> ThemeSettings {
    if settings {
        store::draft_appearance()
    } else {
        prefs::saved()
    }
}
fn plugin(settings: bool) -> Option<String> {
    if settings {
        store::draft_theme()
    } else {
        plugins::catalog().active_theme.clone()
    }
}
fn adjust(settings: bool, change: impl FnOnce(&mut ThemeSettings)) {
    let mut value = current(settings);
    change(&mut value);
    prefs::choose(settings, value, plugin(settings))
}
fn mode_key(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::System => {
            if nsh_core::element::dark() {
                "projects.dark"
            } else {
                "projects.light"
            }
        }
        ThemeMode::Light => "projects.light",
        ThemeMode::Dark => "projects.dark",
        ThemeMode::HighContrast => "appearance.contrast",
    }
}
fn mode_label(settings: bool) -> SharedString {
    let value = current(settings);
    if super::palette::high_contrast(&value, nsh_core::element::dark()) {
        return tr("appearance.contrast")();
    }
    if let Some(id) = plugin(settings)
        && let Some(p) = plugins::catalog().themes.iter().find(|p| p.id == id)
    {
        return p.name.clone().into();
    }
    if let Some(path) = value.custom {
        let name = prefs::name();
        if !name.is_empty() {
            return name.into();
        }
        return path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
            .into();
    }
    tr(mode_key(value.mode))()
}

fn selected_mode(settings: bool) -> Option<ThemeMode> {
    let prefs = current(settings);
    let dark = nsh_core::element::dark();
    if super::palette::high_contrast(&prefs, dark) {
        return Some(ThemeMode::HighContrast);
    }
    if prefs.custom.is_some()
        || plugin(settings).is_some_and(|id| plugins::catalog().themes.iter().any(|p| p.id == id))
    {
        return None;
    }
    Some(match prefs.mode {
        ThemeMode::System if dark => ThemeMode::Dark,
        ThemeMode::System => ThemeMode::Light,
        mode => mode,
    })
}
fn choose_mode(settings: bool, mode: ThemeMode) {
    let value = ThemeSettings {
        mode,
        custom: None,
        ..current(settings)
    };
    prefs::choose(settings, value, None);
}
pub(crate) fn combo(
    id: &'static str,
    label: impl Fn() -> SharedString + Copy + 'static,
) -> nsh_base::MenuElement {
    let key = match id {
        "appearance.zoom" => "customize.zoom",
        "appearance.font_size" => "customize.font_size",
        key => key,
    };
    popup_menu().trigger(
        view()
            .test_id(id)
            .accessible(true)
            .label(move || SharedString::from(format!("{}: {}", tr(key)(), label())))
            .focusable(true)
            .cursor_pointer()
            .w(px(198.))
            .min_w(px(96.))
            .flex_shrink(1.)
            .style_when(
                move || crate::controls::text_scale() > 1.0,
                |s| s.w(relative(1.0)).min_w(px(0.0)),
            )
            .min_h(px(27.))
            .py_1()
            .px_2()
            .flex_row()
            .items_center()
            .gap_1()
            .rounded(px(4.))
            .border_1()
            .border_color(|| theme().input)
            .hover(|s| s.bg(|| theme().accent))
            .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
            .child(
                text(label)
                    .min_w(px(0.))
                    .flex_1()
                    .text_size(px(13.5))
                    .line_height(LineHeight::Normal)
                    .truncate(),
            )
            .child(lucide_icon(Lucide::ChevronDown, 13., || {
                color(theme().muted_foreground)
            })),
    )
}
fn themes(settings: bool) -> impl IntoElement {
    let mut menu = combo("appearance.theme", move || mode_label(settings));
    let selected = computed(move || selected_mode(settings));
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::HighContrast] {
        let active = move || selected.get() == Some(mode);
        menu = menu.child(icon_menu_radio_action(
            active,
            tr(mode_key(mode)),
            move || choose_mode(settings, mode),
        ));
    }
    menu = menu.child(each(
        || {
            plugins::catalog()
                .themes
                .iter()
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect::<Vec<_>>()
        },
        |(id, _)| id.clone(),
        move |item, _| {
            let active = move || {
                selected.get().is_none()
                    && item.with(|(id, _)| plugin(settings).as_ref() == Some(id))
            };
            let label = move || item.with(|(_, name)| SharedString::from(name.clone()));
            icon_menu_radio_action(active, label, move || {
                let id = item.with_untracked(|(id, _)| id.clone());
                prefs::choose(
                    settings,
                    super::select_external(current(settings), None),
                    Some(id),
                );
            })
        },
    ));
    menu.child(menu_divider()).child(icon_menu_action(
        Some(Lucide::FolderOpen),
        tr("appearance.import"),
        None,
        move || prefs::import(settings),
    ))
}
pub(crate) fn quick_menu_entries(prefix: &'static str) -> Vec<AnyElement> {
    let selected = computed(|| selected_mode(false));
    let mut items = Vec::new();
    for (mode, suffix) in [
        (ThemeMode::Light, "light"),
        (ThemeMode::Dark, "dark"),
        (ThemeMode::HighContrast, "contrast"),
    ] {
        let active = move || selected.get() == Some(mode);
        let id = format!("{prefix}.{suffix}");
        items.push(
            icon_menu_radio_action(active, tr(mode_key(mode)), move || choose_mode(false, mode))
                .test_id(&id)
                .into_element(),
        );
    }
    let plugin_themes = plugins::catalog().themes.clone();
    if !plugin_themes.is_empty() {
        items.push(menu_divider().into_element());
        for theme_item in plugin_themes {
            let theme_id = theme_item.id.clone();
            let active_id = theme_id.clone();
            let select_id = theme_id.clone();
            let name = SharedString::from(theme_item.name);
            let test_id = format!("{prefix}.plugin.{theme_id}");
            items.push(
                icon_menu_radio_action(
                    move || {
                        selected.get().is_none()
                            && plugins::catalog().active_theme.as_deref()
                                == Some(active_id.as_str())
                    },
                    name,
                    move || {
                        prefs::choose(
                            false,
                            super::select_external(current(false), None),
                            Some(select_id.clone()),
                        );
                    },
                )
                .test_id(&test_id)
                .into_element(),
            );
        }
    }
    let sync_id = format!("{prefix}.sync");
    let import_id = format!("{prefix}.import");
    items.push(menu_divider().into_element());
    items.push(
        icon_menu_check_action_with_shortcut(
            || current(false).mode == ThemeMode::System,
            tr("appearance.sync"),
            "",
            || {
                let enabled = current(false).mode != ThemeMode::System;
                adjust(false, |prefs| {
                    prefs.mode = if enabled {
                        ThemeMode::System
                    } else if !nsh_core::element::dark() {
                        ThemeMode::Light
                    } else if prefs.contrast_at_night {
                        ThemeMode::HighContrast
                    } else {
                        ThemeMode::Dark
                    };
                });
            },
        )
        .test_id(&sync_id)
        .into_element(),
    );
    items.push(menu_divider().into_element());
    items.push(
        icon_menu_action(
            Some(Lucide::FolderOpen),
            tr("appearance.import"),
            None,
            || prefs::import(false),
        )
        .test_id(&import_id)
        .into_element(),
    );
    items
}

pub(crate) fn editor_scheme(settings: bool) -> impl IntoElement {
    scheme(settings, false)
}

fn scheme(settings: bool, terminal: bool) -> impl IntoElement {
    let label = move |value: ColorScheme| {
        tr(match value {
            ColorScheme::Inherit if terminal => "appearance.editor_default",
            ColorScheme::Inherit => "appearance.default",
            ColorScheme::Dark => "projects.dark",
            ColorScheme::Light => "projects.light",
            ColorScheme::HighContrast => "appearance.contrast",
        })()
    };
    let mut menu = combo(
        if terminal {
            "appearance.terminal"
        } else {
            "appearance.scheme"
        },
        move || {
            let value = current(settings);
            label(if terminal {
                value.terminal
            } else {
                value.editor
            })
        },
    );
    for value in [
        ColorScheme::Inherit,
        ColorScheme::Light,
        ColorScheme::Dark,
        ColorScheme::HighContrast,
    ] {
        menu = menu.child(icon_menu_radio_action(
            move || {
                let cur = current(settings);
                if terminal {
                    cur.terminal == value
                } else {
                    cur.editor == value
                }
            },
            move || label(value),
            move || {
                adjust(settings, |p| {
                    if terminal {
                        p.terminal = value
                    } else {
                        p.editor = value
                    }
                })
            },
        ))
    }
    menu
}
fn row(label: &'static str, settings: bool, indent: bool) -> View {
    let offset = if settings && indent { 20. } else { 0. };
    view()
        .w_full()
        .min_w(px(0.))
        .flex_row()
        .flex_wrap()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .pl(px(offset))
        .child(
            text(tr(label))
                .w(move || px((140. - offset) * crate::store::interface_font_scale()))
                .max_w(relative(1.))
                .text_size(px(13.5))
                .line_height(LineHeight::Normal),
        )
}
pub(crate) fn preference(label: &'static str, control: impl IntoElement) -> View {
    row(label, false, false).child(
        view()
            .flex_none()
            .min_h(px(27.))
            .style_when(
                move || crate::controls::text_scale() > 1.0,
                |s| s.w(relative(1.0)).max_w(relative(1.0)),
            )
            .child(control),
    )
}
pub(crate) fn choose_icon_theme(settings: bool, id: Option<String>) {
    adjust(settings, |prefs| prefs.icon_theme = id);
}

fn icon_theme_label(settings: bool) -> SharedString {
    if let Some(id) = current(settings).icon_theme
        && let Some(found) = plugins::catalog().icon_themes.iter().find(|t| t.id == id)
    {
        return found.name.clone().into();
    }
    tr("appearance.icon_theme_default")()
}

fn icon_themes_menu(settings: bool) -> impl IntoElement {
    let mut menu = combo("appearance.icon_theme", move || icon_theme_label(settings));
    menu = menu.child(icon_menu_radio_action(
        move || {
            let active = current(settings).icon_theme;
            active
                .as_deref()
                .is_none_or(|id| !plugins::catalog().icon_themes.iter().any(|t| t.id == id))
        },
        tr("appearance.icon_theme_default"),
        move || choose_icon_theme(settings, None),
    ));
    menu.child(each(
        || {
            plugins::catalog()
                .icon_themes
                .iter()
                .map(|theme| (theme.id.clone(), theme.name.clone()))
                .collect::<Vec<_>>()
        },
        |(id, _)| id.clone(),
        move |item, _| {
            let active = move || {
                item.with(|(id, _)| current(settings).icon_theme.as_deref() == Some(id.as_str()))
            };
            let label = move || item.with(|(_, name)| SharedString::from(name.clone()));
            icon_menu_radio_action(active, label, move || {
                let id = item.with_untracked(|(id, _)| id.clone());
                choose_icon_theme(settings, Some(id));
            })
        },
    ))
}

pub(crate) fn icon_theme_row(settings: bool) -> impl IntoElement {
    row("appearance.icon_theme", settings, false).child(icon_themes_menu(settings))
}

pub(crate) fn selector(settings: bool) -> impl IntoElement {
    let sync = move || current(settings).mode == ThemeMode::System;
    view()
        .w_full()
        .flex_col()
        .flex_shrink_0()
        .gap_2()
        .child(
            row("appearance.theme", settings, false)
                .child(themes(settings))
                .child(option_checkbox("appearance.sync", sync, move |enabled| {
                    adjust(settings, |prefs| {
                        prefs.mode = if enabled {
                            ThemeMode::System
                        } else if !nsh_core::element::dark() {
                            ThemeMode::Light
                        } else if prefs.contrast_at_night {
                            ThemeMode::HighContrast
                        } else {
                            ThemeMode::Dark
                        };
                    })
                }))
                .child(when(sync, move || {
                    icon_menu(Lucide::Settings, "appearance.preferred", 26.)
                        .child(icon_menu_radio_action(
                            move || !current(settings).contrast_at_night,
                            tr("appearance.night_dark"),
                            move || adjust(settings, |p| p.contrast_at_night = false),
                        ))
                        .child(icon_menu_radio_action(
                            move || current(settings).contrast_at_night,
                            tr("appearance.night_contrast"),
                            move || adjust(settings, |p| p.contrast_at_night = true),
                        ))
                }))
                .child(when(
                    move || !sync(),
                    || {
                        lucide_icon(Lucide::Settings, 15., || {
                            color(theme().muted_foreground).opacity(0.5)
                        })
                    },
                )),
        )
        .child(
            row("appearance.scheme", settings, true).child(
                view()
                    .flex_row()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .style_when(move || crate::controls::text_scale() > 1.0, |s| s.w_full())
                    .child(editor_scheme(settings))
                    .child(
                        icon_menu(Lucide::Settings, "appearance.actions", 26.)
                            .child(icon_menu_action(
                                Some(Lucide::FileDown),
                                tr("appearance.export"),
                                None,
                                move || prefs::export(settings),
                            ))
                            .child(icon_menu_action(
                                Some(Lucide::FolderOpen),
                                tr("appearance.import"),
                                None,
                                move || prefs::import(settings),
                            )),
                    ),
            ),
        )
        .child(when(
            move || settings,
            move || row("appearance.terminal", settings, true).child(scheme(settings, true)),
        ))
        .child(when(
            move || !settings && !plugins::catalog().icon_themes.is_empty(),
            move || icon_theme_row(false),
        ))
        .child(when(
            || !prefs::issue().is_empty(),
            || {
                text(prefs::issue)
                    .text_size(px(12.))
                    .text_color(|| theme().destructive)
            },
        ))
}

#[cfg(test)]
mod tests;
