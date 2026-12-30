//! Mnemonic bookmark assignment and the Recent Locations switcher.
use crate::controls::{
    button, code, modal_layer, modal_shell, option_checkbox, popup_key, secondary_button,
    text_field,
};
use crate::i18n::{tr, tr_string};
use crate::store;
use nsh_base::theme;
use nsh_core::LineHeight;
use nsh_core::prelude::*;

fn location_label(path: &std::path::Path, line: u32) -> String {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    format!("{name}:{line}")
}

fn mnemonic_slot(key: char, bookmark: Option<open_deveco_core::Bookmark>) -> impl IntoElement {
    let detail = match &bookmark {
        Some(bookmark) if !bookmark.description.trim().is_empty() => {
            bookmark.description.trim().to_owned()
        }
        Some(bookmark) => location_label(&bookmark.path, bookmark.line),
        None => "—".to_owned(),
    };
    let location = bookmark
        .as_ref()
        .map(|bookmark| location_label(&bookmark.path, bookmark.line))
        .unwrap_or_default();
    button()
        .test_id(&format!("mnemonic-slot-{key}"))
        .w(px(78.))
        .h(px(54.))
        .flex_shrink_0()
        .flex_col()
        .items_start()
        .justify_center()
        .gap_0p5()
        .px_1p5()
        .rounded(px(4.))
        .border_1()
        .border_color(|| theme().border)
        .bg(|| theme().background)
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || store::navigation::choose_mnemonic(key))
        .child(
            text(key.to_string())
                .font_family("monospace")
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.))
                .text_color(|| theme().foreground),
        )
        .child(
            text(detail)
                .w_full()
                .truncate()
                .text_size(px(10.))
                .text_color(|| theme().muted_foreground),
        )
        .when(bookmark.is_some(), move |slot| {
            slot.tooltip(crate::controls::hint_tooltip(SharedString::from(location)))
        })
}

pub(crate) fn mnemonic_modal() -> impl IntoElement {
    super::dismiss_on_escape(store::navigation::close_mnemonic_modal);
    let position = store::navigation::cursor_location()
        .map(|(path, line, column)| format!("{}:{line}:{column}", path.display()))
        .unwrap_or_default();
    modal_layer(
        tr("navigation.mnemonic_title"),
        145,
        modal_shell(560.0)
            .test_id("mnemonic-modal")
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(tr("navigation.mnemonic_title"))
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().popover_foreground),
                    )
                    .child(
                        text(position)
                            .max_w(relative(0.5))
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    ),
            )
            .child(
                text(tr("navigation.mnemonic_hint"))
                    .text_size(px(12.))
                    .line_height(LineHeight::Normal)
                    .text_color(|| theme().muted_foreground),
            )
            .child(
                view()
                    .w_full()
                    .flex_col()
                    .gap_1()
                    .child(
                        text(tr("navigation.mnemonic_description"))
                            .text_size(px(12.))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        text_field()
                            .test_id("mnemonic-description")
                            .auto_focus(true)
                            .w_full()
                            .value(store::navigation::mnemonic_description)
                            .placeholder(tr_string("navigation.mnemonic_description_placeholder"))
                            .on_change(move |value: &str| {
                                store::navigation::set_mnemonic_description(value.to_owned())
                            }),
                    ),
            )
            .child(
                view()
                    .test_id("mnemonic-slots")
                    .w_full()
                    .flex_row()
                    .flex_wrap()
                    .gap_1p5()
                    .child(dynamic(|| {
                        store::navigation::mnemonic_slots()
                            .into_iter()
                            .map(|(key, bookmark)| mnemonic_slot(key, bookmark).into_element())
                            .collect::<Vec<_>>()
                    })),
            )
            .child(
                view().w_full().flex_row().justify_end().child(
                    secondary_button(tr("modals.cancel"), store::navigation::close_mnemonic_modal)
                        .test_id("mnemonic-cancel"),
                ),
            ),
    )
}

fn recent_row(index: usize, location: store::navigation::RecentLocation) -> impl IntoElement {
    let name = location
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file")
        .to_owned();
    let parent = location
        .path
        .parent()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let meta = if location.column > 1 {
        format!("{name}:{}:{}", location.line, location.column)
    } else {
        format!("{name}:{}", location.line)
    };
    let selected = move || store::navigation::recent_locations_selected() == index;
    view()
        .test_id(&format!("recent-location-{index}"))
        .role(AccessibilityRole::Option)
        .accessibility_state(move || AccessibilityState {
            selected: selected(),
            ..Default::default()
        })
        .w_full()
        .flex_col()
        .gap_1()
        .p_1p5()
        .rounded(px(4.))
        .border_1()
        .border_color(move || {
            if selected() {
                theme().ring
            } else {
                theme().border
            }
        })
        .style_when(selected, |s| s.bg(|| theme().accent))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || {
            store::navigation::choose_recent_location(index);
        })
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    text(meta)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12.5))
                        .text_color(|| theme().foreground),
                )
                .when(location.changed, |row| {
                    row.child(
                        text(tr("navigation.recent_changed"))
                            .px_1()
                            .rounded(px(3.))
                            .text_size(px(10.))
                            .text_color(|| theme().ring),
                    )
                })
                .child(
                    text(parent)
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(code::snippet(
            &format!("recent-location-code-{index}"),
            &location.lines,
            location.target,
            &location.path,
            9,
        ))
}

pub(crate) fn recent_locations_modal() -> impl IntoElement {
    super::dismiss_on_escape(store::navigation::close_recent_locations);
    popup_key("down", move || {
        store::navigation::move_recent_locations_selection(1)
    });
    popup_key("up", move || {
        store::navigation::move_recent_locations_selection(-1)
    });
    let choose = move || {
        let index = store::navigation::recent_locations_selected();
        store::navigation::choose_recent_location(index);
    };
    modal_layer(
        tr("navigation.recent_locations"),
        145,
        modal_shell(720.0)
            .test_id("recent-locations")
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(tr("navigation.recent_locations"))
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().popover_foreground),
                    )
                    .child(
                        option_checkbox(
                            "navigation.recent_only_changed",
                            store::navigation::recent_locations_changed_only,
                            move |checked| {
                                if store::navigation::recent_locations_changed_only() != checked {
                                    store::navigation::toggle_recent_locations_changed_only();
                                }
                            },
                        )
                        .test_id("recent-locations-changed"),
                    ),
            )
            .child(
                text_field()
                    .test_id("recent-locations-search")
                    .auto_focus(true)
                    .w_full()
                    .value(store::navigation::recent_locations_query)
                    .placeholder(tr_string("navigation.recent_placeholder"))
                    .on_change(move |value: &str| {
                        store::navigation::set_recent_locations_query(value.to_owned())
                    })
                    .on_submit(move |_: &str| choose()),
            )
            .child(
                scroll().w_full().max_h(px(420.)).child(
                    view()
                        .role(AccessibilityRole::Listbox)
                        .w_full()
                        .flex_col()
                        .gap_1p5()
                        .child(dynamic(|| {
                            let rows = store::navigation::recent_locations();
                            if rows.is_empty() {
                                let filtering = !store::navigation::recent_locations_query()
                                    .is_empty()
                                    || store::navigation::recent_locations_changed_only();
                                return view()
                                    .child(
                                        text(if filtering {
                                            tr("navigation.recent_no_match")
                                        } else {
                                            tr("navigation.recent_empty")
                                        })
                                        .test_id("recent-locations-empty")
                                        .p_2()
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground),
                                    )
                                    .into_element();
                            }
                            view()
                                .w_full()
                                .flex_col()
                                .gap_1p5()
                                .children(
                                    rows.into_iter()
                                        .take(30)
                                        .enumerate()
                                        .map(|(index, location)| {
                                            recent_row(index, location).into_element()
                                        })
                                        .collect::<Vec<_>>(),
                                )
                                .into_element()
                        })),
                ),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(tr("navigation.recent_hint"))
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        secondary_button(
                            tr("modals.cancel"),
                            store::navigation::close_recent_locations,
                        )
                        .test_id("recent-locations-cancel"),
                    ),
            ),
    )
}

fn recent_files_title() -> impl Fn() -> SharedString + Copy + 'static {
    move || {
        if store::navigation::recent_files_changed_only() {
            tr("navigation.recent_changed_files")()
        } else {
            tr("navigation.recent_files")()
        }
    }
}

fn recent_file_row(index: usize, file: store::navigation::RecentFile) -> impl IntoElement {
    let selected = move || store::navigation::recent_files_selected() == index;
    view()
        .test_id(&format!("recent-file-{index}"))
        .role(AccessibilityRole::Option)
        .accessibility_state(move || AccessibilityState {
            selected: selected(),
            ..Default::default()
        })
        .w_full()
        .flex_col()
        .gap_0p5()
        .p_1p5()
        .rounded(px(4.))
        .border_1()
        .border_color(move || {
            if selected() {
                theme().ring
            } else {
                theme().border
            }
        })
        .style_when(selected, |s| s.bg(|| theme().accent))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(move || {
            store::navigation::choose_recent_file(index);
        })
        .child(
            text(file.name)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(12.5))
                .text_color(|| theme().foreground),
        )
        .child(
            text(file.location)
                .w_full()
                .truncate()
                .text_size(px(11.))
                .text_color(|| theme().muted_foreground),
        )
}

pub(crate) fn recent_files_modal() -> impl IntoElement {
    super::dismiss_on_escape(store::navigation::close_recent_files);
    popup_key("down", move || {
        store::navigation::move_recent_files_selection(1)
    });
    popup_key("up", move || {
        store::navigation::move_recent_files_selection(-1)
    });
    let choose = move || {
        let index = store::navigation::recent_files_selected();
        store::navigation::choose_recent_file(index);
    };
    modal_layer(
        recent_files_title(),
        145,
        modal_shell(720.0)
            .test_id("recent-files")
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(recent_files_title())
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().popover_foreground),
                    )
                    .child(
                        option_checkbox(
                            "navigation.recent_files_only_changed",
                            store::navigation::recent_files_changed_only,
                            move |checked| {
                                if store::navigation::recent_files_changed_only() != checked {
                                    store::navigation::toggle_recent_files_changed_only();
                                }
                            },
                        )
                        .test_id("recent-files-changed"),
                    ),
            )
            .child(
                text_field()
                    .test_id("recent-files-search")
                    .auto_focus(true)
                    .w_full()
                    .value(store::navigation::recent_files_query)
                    .placeholder(tr_string("navigation.recent_files_placeholder"))
                    .on_change(move |value: &str| {
                        store::navigation::set_recent_files_query(value.to_owned())
                    })
                    .on_submit(move |_: &str| choose()),
            )
            .child(
                scroll().w_full().max_h(px(420.)).child(
                    view()
                        .role(AccessibilityRole::Listbox)
                        .w_full()
                        .flex_col()
                        .gap_1p5()
                        .child(dynamic(|| {
                            let rows = store::navigation::recent_files();
                            if rows.is_empty() {
                                let filtering = !store::navigation::recent_files_query().is_empty()
                                    || store::navigation::recent_files_changed_only();
                                return view()
                                    .child(
                                        text(if filtering {
                                            tr("navigation.recent_files_no_match")
                                        } else {
                                            tr("navigation.recent_files_empty")
                                        })
                                        .test_id("recent-files-empty")
                                        .p_2()
                                        .text_size(px(12.))
                                        .text_color(|| theme().muted_foreground),
                                    )
                                    .into_element();
                            }
                            view()
                                .w_full()
                                .flex_col()
                                .gap_1p5()
                                .children(
                                    rows.into_iter()
                                        .take(50)
                                        .enumerate()
                                        .map(|(index, file)| {
                                            recent_file_row(index, file).into_element()
                                        })
                                        .collect::<Vec<_>>(),
                                )
                                .into_element()
                        })),
                ),
            )
            .child(
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        text(tr("navigation.recent_files_hint"))
                            .text_size(px(11.5))
                            .text_color(|| theme().muted_foreground),
                    )
                    .child(
                        secondary_button(
                            tr("modals.cancel"),
                            store::navigation::close_recent_files,
                        )
                        .test_id("recent-files-cancel"),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_core::platform::Os;
    use nsh_testing::Headless;
    use std::time::Duration;

    const TIMEOUT: Duration = Duration::from_secs(1);

    #[component]
    fn MnemonicHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::projects::test_scope();
        store::seed_project_root(std::path::PathBuf::from("/samples/bookmarks-modal-486"));
        store::seed_plugin_editor_arkts("one\ntwo\nthree\nfour\nfive");
        store::set_editor_cursor_pos(3, 1);
        crate::workbench::bind(false);
        let reloads = signal(0u32);
        view()
            .size_full()
            .flex_col()
            .child(
                nsh_base::button()
                    .on_press(|| store::set_editor_cursor_pos(1, 1))
                    .child(text("Top")),
            )
            .child(
                nsh_base::button()
                    .on_press(move || {
                        reloads.update(|count| *count += 1);
                        store::navigation::reload_bookmarks();
                    })
                    .child(text("Reload")),
            )
            .child(text(move || {
                let saved: Vec<_> = store::navigation::bookmarks_all()
                    .into_iter()
                    .map(|bookmark| (bookmark.description, bookmark.mnemonic, bookmark.line))
                    .collect();
                format!("Reloaded {} Bookmarks {saved:?}", reloads.get())
            }))
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(when(store::navigation::mnemonic_open, mnemonic_modal))
    }

    fn start_mnemonic() -> Headless {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<MnemonicHarness>());
        config.viewport = nsh_engine::Size::new(px(900.), px(620.));
        config.environment.os = Os::Linux;
        Headless::start(config).unwrap()
    }

    #[test]
    fn mnemonic_bookmark_is_described_persisted_and_jumped_with_ctrl_digit() -> Result<(), String> {
        let mut app = start_mnemonic();
        app.wait_for("Cursor 3:1")?;
        app.press_key("ctrl+shift+f11")?;
        app.wait_for("id:mnemonic-modal")?;
        app.type_text("id:mnemonic-description", "Entry point")?;
        app.press("id:mnemonic-slot-1")?;
        app.wait_for_gone("id:mnemonic-modal", TIMEOUT)?;
        app.wait_for("Reloaded 0 Bookmarks [(\"Entry point\", Some('1'), 3)]")?;
        app.press("Reload")?;
        app.wait_for("Reloaded 1 Bookmarks [(\"Entry point\", Some('1'), 3)]")?;
        app.press("Top")?;
        app.wait_for("Cursor 1:1")?;
        app.press_key("ctrl+1")?;
        app.wait_for("Cursor 3:1")
    }

    #[component]
    fn RecentHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        crate::projects::test_scope();
        store::seed_project_root(std::path::PathBuf::from("/samples/recent-modal-486"));
        store::seed_plugin_editor_arkts("l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10");
        store::set_editor_cursor_pos(7, 1);
        store::update_active_content("l1\nl2\nl3\nl4\nl5\nl6\nchanged\nl7\nl8\nl9\nl10".into());
        store::navigation::jump(2, 1);
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let rows: Vec<_> = store::navigation::recent_locations()
                    .into_iter()
                    .map(|location| (location.line, location.changed))
                    .collect();
                format!(
                    "Recent {rows:?} Selected {}",
                    store::navigation::recent_locations_selected()
                )
            }))
            .child(text(|| {
                let (line, column) = store::editor_cursor_pos();
                format!("Cursor {line}:{column}")
            }))
            .child(when(
                store::navigation::recent_locations_open,
                recent_locations_modal,
            ))
    }

    fn start_recent() -> Headless {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentHarness>());
        config.viewport = nsh_engine::Size::new(px(960.), px(720.));
        config.environment.os = Os::Linux;
        Headless::start(config).unwrap()
    }

    #[test]
    fn recent_locations_show_snippets_filter_changed_and_jump() -> Result<(), String> {
        let mut app = start_recent();
        app.wait_for("Recent [(2, false), (7, true)] Selected 0")?;
        app.press_key("mod+shift+e")?;
        app.wait_for("id:recent-locations")?;
        app.wait_for("id:recent-location-0")?;
        app.wait_for("id:recent-location-code-0")?;
        app.press_key("down")?;
        app.wait_for("Recent [(2, false), (7, true)] Selected 1")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:recent-locations", TIMEOUT)?;
        app.wait_for("Cursor 7:1")?;
        app.press_key("mod+shift+e")?;
        app.wait_for("id:recent-locations")?;
        app.press("id:recent-locations-changed")?;
        app.wait_for("Recent [(7, true)] Selected 0")?;
        app.type_text("id:recent-locations-search", "zzz")?;
        app.wait_for("id:recent-locations-empty")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:recent-locations", TIMEOUT)
    }

    #[component]
    fn RecentFilesHarness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::projects::test_scope();
        store::seed_project_root(std::path::PathBuf::from("/samples/recent-files-956"));
        store::seed_test_files(&[
            ("pkgA/Index.ets", "l1\nl2\nl3", false, false),
            ("pkgB/Index.ets", "b1\nb2\nb3", false, false),
            ("C.ets", "c1\nc2", false, false),
        ]);
        store::select_file(0);
        store::update_active_content("l1\nedited\nl3".into());
        store::set_editor_cursor_pos(3, 1);
        store::update_active_content("l1\nedited\nedited2".into());
        store::select_file(1);
        store::select_file(2);
        crate::workbench::apply_keymap(Default::default());
        crate::workbench::bind(false);
        let probe = signal(String::new());
        view()
            .size_full()
            .flex_col()
            .child(
                crate::controls::secondary_button("Recent Changed Action", || {
                    (crate::workbench::action("navigation.recent_changed_files").run)()
                })
                .test_id("recent-changed-action"),
            )
            .child(
                text_field()
                    .test_id("recent-files-probe")
                    .auto_focus(true)
                    .value(move || probe.get())
                    .on_change(move |value: &str| probe.set(value.to_owned())),
            )
            .child(text(move || format!("probe={}", probe.get())))
            .child(text(|| {
                let rows: Vec<_> = store::navigation::recent_files()
                    .into_iter()
                    .map(|file| file.path.display().to_string())
                    .collect();
                format!("rows={}", rows.join("|"))
            }))
            .child(when(
                store::navigation::recent_files_open,
                recent_files_modal,
            ))
    }

    fn start_recent_files() -> Headless {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<RecentFilesHarness>());
        config.viewport = nsh_engine::Size::new(px(960.), px(720.));
        config.environment.os = Os::Linux;
        Headless::start(config).unwrap()
    }

    #[test]
    fn recent_files_search_dedupe_changed_filter_and_escape_focus_return() -> Result<(), String> {
        let mut app = start_recent_files();
        app.wait_for("rows=C.ets|pkgB/Index.ets|pkgA/Index.ets")?;
        app.wait_for("probe=")?;

        // Escape closes the picker and returns focus to the text input.
        app.press_key("mod+e")?;
        app.wait_for("id:recent-files")?;
        app.wait_for("id:recent-file-0")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:recent-files", TIMEOUT)?;
        app.press_key("p")?;
        app.wait_for("probe=p")?;

        // Search matches the path and picks one of two duplicate basenames.
        app.press_key("mod+e")?;
        app.wait_for("id:recent-files")?;
        app.type_text("id:recent-files-search", "pkgA/Index")?;
        app.wait_for("rows=pkgA/Index.ets")?;
        app.wait_for("id:recent-file-0")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:recent-files", TIMEOUT)?;

        // The changed-only filter excludes browse-only files.
        app.press_key("mod+e")?;
        app.wait_for("id:recent-files")?;
        app.press("id:recent-files-changed")?;
        app.wait_for("rows=pkgA/Index.ets")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:recent-files", TIMEOUT)?;

        // The Recently Changed Files action opens the picker already filtered.
        app.press("id:recent-changed-action")?;
        app.wait_for("id:recent-files")?;
        app.wait_for("id:recent-files-changed")?;
        app.wait_for("rows=pkgA/Index.ets")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:recent-files", TIMEOUT)
    }
}
