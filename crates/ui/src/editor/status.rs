//! Editor controls along the bottom edge of the workspace.
use crate::{
    controls::{
        icon_button, icon_menu_action, icon_menu_check_action, lucide_icon, menu_divider,
        popup_menu, semantic_icon,
    },
    i18n::tr,
    icons::{self, Lucide},
    store::{
        self,
        format::{self, Ending},
        navigation as nav,
    },
};
use nsh_base::{PopoverEvent, theme, tooltip};
use nsh_core::prelude::*;

pub(crate) fn segment(
    name: SharedString,
    parent: Option<SharedString>,
    is_file: bool,
    root: bool,
) -> impl IntoElement {
    let open = signal(false);
    let folder = signal(parent);
    let id = if root {
        "root".to_owned()
    } else {
        name.to_string()
    };
    let title = name.clone();
    let icon = if root {
        Lucide::FolderRoot
    } else {
        Lucide::Folder
    };
    let mut label = view()
        .test_id(&format!("crumb-{id}"))
        .accessible(true)
        .focusable(true)
        .flex_row()
        .h(px(23.))
        .items_center()
        .px_1()
        .gap_1()
        .rounded(px(3.))
        .hover(|s| s.bg(|| theme().accent))
        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring));
    if is_file {
        label = label.child(semantic_icon(icons::file_icon_for_path(&name, None), 14.));
    } else if root {
        label = label.child(lucide_icon(icon, 14., || color(theme().ring)));
    } else {
        label = label.child(lucide_icon(icon, 14., || color(theme().muted_foreground)));
    }
    let initial = folder.get_untracked();
    let home = initial.clone();
    nsh_base::popover()
        .placement(Placement::Top)
        .open(move || Some(open.get()))
        .on_open_change(move |event: &PopoverEvent| {
            if let PopoverEvent::OpenChange(value, _) = event {
                if *value {
                    folder.set(initial.clone());
                }
                open.set(*value);
            }
        })
        .popup_style(|s| {
            s.p_1()
                .rounded_md()
                .shadow_md()
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
        })
        .trigger(
            label.child(
                text(name)
                    .truncate()
                    .max_w(px(if is_file { 154. } else { 104. }))
                    .text_size(px(12.5))
                    .text_color(move || {
                        if is_file {
                            theme().foreground
                        } else {
                            theme().muted_foreground
                        }
                    }),
            ),
        )
        .child(when(
            move || open.get(),
            move || {
                let title = title.clone();
                let home = home.clone();
                scroll().w(px(246.)).max_h(px(340.)).child(dynamic(move || {
                    let mut list = view().w_full().flex_col();
                    let dir = folder.get();
                    let mut entries = nav::children(dir.as_deref());
                    entries
                        .sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
                    if is_file && dir == home {
                        let symbols = store::outline_symbols();
                        let has_symbols = !symbols.is_empty();
                        for symbol in symbols {
                            let line = symbol.line;
                            list = list.child(item(
                                symbol.name.into(),
                                Lucide::Braces,
                                false,
                                move || {
                                    open.set(false);
                                    nav::jump(line, 1);
                                },
                            ));
                        }
                        if has_symbols {
                            list = list.child(menu_divider());
                        }
                    }
                    if let Some(dir) = dir {
                        let up = dir
                            .rsplit_once('/')
                            .map(|(p, _)| SharedString::from(p.to_owned()));
                        list = list.child(item("..".into(), Lucide::ArrowLeft, false, move || {
                            folder.set(up.clone())
                        }));
                    }
                    for entry in entries {
                        let chosen = entry.name == title;
                        let id = entry.id;
                        if entry.is_dir {
                            list =
                                list.child(item(entry.name, Lucide::Folder, chosen, move || {
                                    folder.set(Some(id.clone()))
                                }));
                        } else if let Some(idx) = entry.file_index {
                            list =
                                list.child(item(entry.name, Lucide::FileText, chosen, move || {
                                    open.set(false);
                                    super::activate_file(idx);
                                }));
                        }
                    }
                    list
                }))
            },
        ))
}

pub(crate) fn collapsed_segment(hidden: Vec<(SharedString, SharedString)>) -> impl IntoElement {
    let open = signal(false);
    let active_dir: Signal<Option<SharedString>> = signal(None);
    let tip: SharedString = hidden
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(" / ")
        .into();
    nsh_base::popover()
        .placement(Placement::Top)
        .open(move || Some(open.get()))
        .on_open_change(move |event: &PopoverEvent| {
            if let PopoverEvent::OpenChange(value, _) = event {
                if *value {
                    active_dir.set(None);
                }
                open.set(*value);
            }
        })
        .popup_style(|s| {
            s.p_1()
                .rounded_md()
                .shadow_md()
                .bg(|| theme().popover)
                .border_1()
                .border_color(|| theme().border)
        })
        .trigger(
            view()
                .test_id("crumb-collapsed")
                .accessible(true)
                .focusable(true)
                .h(px(23.))
                .px_1()
                .flex_row()
                .items_center()
                .gap_0p5()
                .rounded(px(3.))
                .hover(|s| s.bg(|| theme().accent))
                .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                .tooltip(tooltip().child(text(tip)))
                .child(lucide_icon(Lucide::Ellipsis, 14., || {
                    color(theme().muted_foreground)
                })),
        )
        .child(when(
            move || open.get(),
            move || {
                let hidden = hidden.clone();
                scroll().w(px(246.)).max_h(px(340.)).child(dynamic(move || {
                    let mut list = view().w_full().flex_col();
                    match active_dir.get() {
                        None => {
                            for (name, rel_dir) in &hidden {
                                let dir = rel_dir.clone();
                                list = list.child(item(
                                    name.clone(),
                                    Lucide::Folder,
                                    false,
                                    move || active_dir.set(Some(dir.clone())),
                                ));
                            }
                        }
                        Some(dir) => {
                            let up = dir
                                .rsplit_once('/')
                                .filter(|(parent, _)| {
                                    hidden.iter().any(|(_, d)| d.as_str() == *parent)
                                })
                                .map(|(parent, _)| SharedString::from(parent.to_owned()));
                            list = list.child(item(
                                "..".into(),
                                Lucide::ArrowLeft,
                                false,
                                move || active_dir.set(up.clone()),
                            ));
                            let mut entries = nav::children(Some(dir.as_str()));
                            entries.sort_by(|a, b| {
                                b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name))
                            });
                            for entry in entries {
                                let id = entry.id;
                                if entry.is_dir {
                                    list = list.child(item(
                                        entry.name,
                                        Lucide::Folder,
                                        false,
                                        move || active_dir.set(Some(id.clone())),
                                    ));
                                } else if let Some(idx) = entry.file_index {
                                    list = list.child(item(
                                        entry.name,
                                        Lucide::FileText,
                                        false,
                                        move || {
                                            open.set(false);
                                            super::activate_file(idx);
                                        },
                                    ));
                                }
                            }
                        }
                    }
                    list
                }))
            },
        ))
}

fn item(
    label: SharedString,
    icon: Lucide,
    selected: bool,
    action: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .role(AccessibilityRole::Button)
        .on_press(action)
        .w_full()
        .flex_shrink_0()
        .flex_row()
        .h(px(24.))
        .px_2()
        .gap_1()
        .items_center()
        .rounded(px(3.))
        .style_when(move || selected, |s| s.bg(|| theme().accent))
        .hover(|s| s.bg(|| theme().sidebar_accent))
        .child(lucide_icon(icon, 14., || color(theme().muted_foreground)))
        .child(text(label).flex_1().truncate().text_size(px(12.5)))
}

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
                            tr("navigation.unlock"),
                            || true,
                            format::toggle_lock,
                        )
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
