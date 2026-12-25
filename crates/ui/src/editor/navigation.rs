//! Source navigation is shared by the native menu, keymap and status bar.
use crate::{
    controls::{popup, popup_tabs, primary_button, secondary_button, selected_input},
    i18n::tr,
    store::{self, format, navigation as nav},
};
use nsh_base::{
    editor::{
        EditorCommand, EditorDecoration, EditorGutterMark, EditorGutterPlacement,
        EditorOverviewRulerLane, EditorOverviewRulerMark, EditorPosition, EditorRange,
    },
    theme,
};
use nsh_core::{element::StyleRefinement, prelude::*};

#[derive(Default, Clone, PartialEq)]
struct Destination(Option<String>);

pub(crate) fn can_open() -> bool {
    !crate::app_menu::distraction_free() && !super::covered_active() && format::active_is_text()
}
pub(crate) fn is_open() -> bool {
    crate::projects::local::<Destination>().with(|d| d.0.is_some())
}
pub(crate) fn open() {
    if can_open() {
        store::hide_signature();
        let (line, col) = store::editor_cursor_pos();
        crate::projects::local::<Destination>().set(Destination(Some(format!("{line}:{col}"))));
    }
}
fn cancel() {
    crate::projects::local::<Destination>().set(Destination::default());
    crate::projects::after_render(|| super::editing::target().focus_source());
}
fn target() -> Option<(u32, u32)> {
    let value = crate::projects::local::<Destination>().get().0?;
    nav::parse_target(
        &value,
        store::editor_cursor_pos().0,
        &format::display(store::active_content()),
    )
}
fn commit() {
    if let Some((line, column)) = target() {
        cancel();
        nav::jump(line, column);
    }
}
pub(crate) fn position(trigger: View) -> impl IntoElement {
    // A tab change can unmount the status controls without a popover event.
    let destination = crate::projects::local::<Destination>();
    cleanup(move || {
        destination.try_set(Destination::default());
    });
    popup(Placement::Top)
        .open(|| Some(is_open()))
        .on_open_change(|ev: &nsh_base::PopoverEvent| match ev {
            nsh_base::PopoverEvent::OpenChange(true, _) => open(),
            nsh_base::PopoverEvent::OpenChange(false, _) => {
                crate::projects::local::<Destination>().set(Destination::default())
            }
            _ => {}
        })
        .trigger(trigger)
        .child(when(is_open, || {
            let name = crate::projects::local::<Destination>()
                .get_untracked()
                .0
                .unwrap_or_default();
            let end = name.len() as u32;
            let (field, input) = selected_input(name, end);
            let dismiss = element_ref();
            let ok = element_ref();
            popup_tabs(vec![field, dismiss, ok]);
            let invalid = computed(|| target().is_none());
            view()
                .flex_col()
                .p_3()
                .gap_2()
                .w(px(308.))
                .child(
                    text(tr("navigation.goto"))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(14.))
                        .text_center(),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(text(tr("navigation.position")).text_size(px(13.)))
                        .child(
                            input
                                .test_id("goto-position")
                                .flex_1()
                                .min_w(px(0.))
                                .h(px(29.))
                                .on_change(|value: &str| {
                                    crate::projects::local::<Destination>()
                                        .set(Destination(Some(value.to_owned())))
                                })
                                .on_submit(|_: &str| commit()),
                        ),
                )
                .child(when(
                    move || invalid.get(),
                    || {
                        text(tr("navigation.invalid"))
                            .text_size(px(12.))
                            .text_color(|| theme().destructive)
                    },
                ))
                .child(
                    view()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(secondary_button(tr("modals.cancel"), cancel).element_ref(&dismiss))
                        .child(
                            primary_button(tr("modals.ok"), commit)
                                .element_ref(&ok)
                                .test_id("goto-submit")
                                .disabled(move || invalid.get()),
                        ),
                )
        }))
}
pub(crate) fn select_next() {
    super::editing::run(EditorCommand::SelectNextOccurrence);
}
pub(super) fn marks(split: impl Into<crate::store::GroupId>) -> Vec<EditorDecoration> {
    nav::bookmarks(split)
        .into_iter()
        .map(|line| {
            let pos = EditorPosition::new(line.saturating_sub(1), 0);
            let mut gutter = EditorGutterMark::default();
            gutter.placement = EditorGutterPlacement::Lines;
            gutter.class = Some("bg-blue-500".into());
            let mut ruler = EditorOverviewRulerMark::default();
            ruler.lane = EditorOverviewRulerLane::Right;
            ruler.style = Some(StyleRefinement::default().bg(crate::theme::link()).into());
            let mut decoration = EditorDecoration::default();
            decoration.range = EditorRange::new(pos, pos);
            decoration.gutter = Some(gutter);
            decoration.overview_ruler = Some(ruler);
            decoration
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn NonTextTabs() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        crate::workbench::bind(false);
        let calls = signal(0);
        crate::bind_main_shortcut("mod+shift+s", move || calls.update(|n| *n += 1));
        let mut tabs = view()
            .size_full()
            .flex_col()
            .child(text(move || format!("Saves {}", calls.get())))
            .child(text(|| {
                let goto = crate::workbench::action("navigation.goto");
                format!(
                    "Go {} blocked {}",
                    (goto.enabled)(),
                    crate::modals::is_open()
                )
            }))
            .child(secondary_button("Open directly", open))
            .child(secondary_button("Switch to image", || {
                store::seed_dirty_project_file("logo.png");
            }));
        for path in [
            "logo.png", "icon.svg", "a.hap", "b.hsp", "c.har", "d.app", "file.ets",
        ] {
            tabs = tabs.child(secondary_button(path, move || {
                store::seed_dirty_project_file(path)
            }));
        }
        tabs.child(crate::editor::status::controls())
    }

    #[test]
    fn media_and_package_tabs_cannot_arm_an_invisible_go_to_line() -> Result<(), String> {
        let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<NonTextTabs>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = nsh_engine::Size::new(px(900.), px(580.));
        let mut app = Headless::start(config).unwrap();
        for (i, path) in ["logo.png", "a.hap", "b.hsp", "c.har", "d.app"]
            .into_iter()
            .enumerate()
        {
            app.wait_for(path)?;
            app.press(path)?;
            app.press_key("mod+g")?;
            app.press("Open directly")?;
            app.wait_for("Go false blocked false")?;
            app.press_key("mod+shift+s")?;
            app.wait_for(&format!("Saves {}", i + 1))?;
        }
        app.press("file.ets")?;
        app.wait_for("Go true blocked false")?;
        app.press_key("mod+g")?;
        app.wait_for("id:goto-position")?;
        app.press_key("escape")?;
        app.wait_for("Go true blocked false")?;
        // SVG opens as editable source text so line navigation is available.
        app.press("icon.svg")?;
        app.wait_for("Go true blocked false")?;
        app.press_key("mod+g")?;
        app.wait_for("id:goto-position")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:goto-position", std::time::Duration::from_secs(1))?;
        app.wait_for("Go true blocked false")?;
        app.press("Switch to image")?;
        app.wait_for("Go false blocked false")?;
        app.press("file.ets")?;
        app.wait_for("Go true blocked false")
    }

    #[component]
    fn Harness() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("first\nsecond\nthird");
        crate::workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(text(|| {
                let (l, c) = store::editor_cursor_pos();
                format!("Cursor {l}:{c}")
            }))
            .child(text(|| format!("Marks {:?}", nav::bookmarks(false))))
            .child(text(|| {
                format!("Disk {:?}", store::active_content().as_str())
            }))
            .child(text(|| {
                format!("Column {}", store::column_selection_mode())
            }))
            .child(crate::editor::editor_pane())
            .child(crate::editor::status::controls())
    }
    fn start() -> Headless {
        let mut cfg = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        cfg.viewport = nsh_engine::Size::new(px(1024.), px(570.));
        cfg.environment.os = nsh_core::platform::Os::Linux;
        Headless::start(cfg).unwrap()
    }
    #[test]
    fn line_column_history_and_gutter_marks() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Cursor 1:1")?;
        app.press_key("ctrl+g")?;
        app.wait_for("id:goto-position")?;
        app.clear("id:goto-position")?;
        app.type_text("id:goto-position", "9:99")?;
        app.press_key("enter")?;
        app.wait_for("Enter a location within this file.")?;
        app.clear("id:goto-position")?;
        app.type_text("id:goto-position", "2:3")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:goto-position", Duration::from_secs(1))?;
        app.wait_for("Cursor 2:3")?;
        app.press_key("ctrl+f11")?;
        app.wait_for("Marks [2]")?;
        app.press_key("alt+left")?;
        app.wait_for("Cursor 1:1")?;
        app.press_key("alt+right")?;
        app.wait_for("Cursor 2:3")?;
        app.press("id:status-position")?;
        app.wait_for("id:goto-position")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:goto-position", Duration::from_secs(1))?;
        app.wait_for("Cursor 2:3")?;
        Ok(())
    }

    #[test]
    fn status_language_switches_and_restores_filename_detection() -> Result<(), String> {
        let mut app = start();
        app.wait_for("id:status-language")?;
        app.press("id:status-language")?;
        app.wait_for("Rust")?;
        app.press("Rust")?;
        app.wait_for("Rust")?;
        app.press("id:status-language")?;
        app.press("Detect from file name")?;
        app.wait_for_gone("Rust", Duration::from_secs(1))?;
        Ok(())
    }

    #[test]
    fn back_and_forward_restore_the_previous_buffer() -> Result<(), String> {
        let mut app = start();
        app.wait_for("inactive.rs")?;
        app.press("inactive.rs")?;
        app.wait_for("Disk \"abc\"")?;
        app.press_key("alt+left")?;
        app.wait_for(r#"Disk "first\nsecond\nthird""#)?;
        app.press_key("alt+right")?;
        app.wait_for("Disk \"abc\"")?;
        Ok(())
    }

    #[test]
    fn status_controls_apply_per_buffer_and_preserve_line_endings() -> Result<(), String> {
        let mut app = start();
        app.wait_for("id:status-ending")?;
        app.press("id:status-ending")?;
        app.press(r"CRLF - Windows (\r\n)")?;
        app.wait_for("CRLF")?;
        app.wait_for(r#"Disk "first\r\nsecond\r\nthird""#)?;
        app.press("id:status-encoding")?;
        app.press("Add BOM")?;
        app.wait_for("UTF-8 BOM")?;
        app.press("id:status-indent")?;
        app.press("4 spaces")?;
        app.wait_for("4 spaces")?;
        app.press("id:status-lock")?;
        app.wait_for("id:status-unlock")?;
        assert!(!app.screen().enabled("id:status-indent")?);
        app.press("id:status-unlock")?;
        app.wait_for("id:status-lock")?;
        assert!(app.screen().enabled("id:status-indent")?);
        app.wait_for("4 spaces")?;
        app.press("id:status-encoding")?;
        app.press("Remove BOM")?;
        app.wait_for("UTF-8")?;
        app.wait_for(r#"Disk "first\r\nsecond\r\nthird""#)?;
        Ok(())
    }

    #[test]
    fn column_selection_indicator_and_shortcut_toggle_mode() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Column false")?;
        app.press("id:status-column-selection")?;
        app.wait_for("Column true")?;
        app.press("id:status-column-selection")?;
        app.wait_for("Column false")?;
        app.press_key("ctrl+shift+8")?;
        app.wait_for("Column true")?;
        app.press("id:status-column-selection")?;
        app.wait_for("Column false")
    }
}
