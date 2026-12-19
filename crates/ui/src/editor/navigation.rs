//! Source navigation is shared by the native menu, keymap and status bar.
use crate::{
    controls::{modal_layer, modal_shell, primary_button, secondary_button, text_field},
    i18n::tr,
    plugins::EditorTarget,
    store::{self, format, navigation as nav},
};
use nsh_base::{
    editor::{
        EditorCommand, EditorDecoration, EditorGutterMark, EditorGutterPlacement, EditorPosition,
        EditorRange,
    },
    theme,
};
use nsh_core::prelude::*;

#[derive(Default, Clone, PartialEq)]
struct Destination(Option<String>);

pub(crate) fn is_open() -> bool {
    crate::projects::local::<Destination>().with(|d| d.0.is_some())
}
pub(crate) fn open() {
    if store::active_file_index().is_some() {
        let (line, col) = store::editor_cursor_pos();
        crate::projects::local::<Destination>().set(Destination(Some(format!("{line}:{col}"))));
    }
}
fn cancel() {
    crate::projects::local::<Destination>().set(Destination::default());
    nsh_core::element::after_render(|| EditorTarget::Primary.focus_source());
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
pub(crate) fn dialog() -> impl IntoElement {
    when(
        || crate::projects::local::<Destination>().with(|d| d.0.is_some()),
        || {
            crate::modals::dismiss_on_escape(cancel);
            let field = element_ref();
            let end = crate::projects::local::<Destination>()
                .with_untracked(|d| d.0.as_ref().map_or(0, |v| v.len() as u32));
            field.on_focus_in(move || field.set_selection(0, end));
            let invalid = computed(|| target().is_none());
            modal_layer(124).child(
                modal_shell(342.)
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
                                text_field()
                                    .test_id("goto-position")
                                    .element_ref(&field)
                                    .auto_focus(true)
                                    .flex_1()
                                    .min_w(px(0.))
                                    .h(px(29.))
                                    .default_value(
                                        crate::projects::local::<Destination>()
                                            .get_untracked()
                                            .0
                                            .unwrap_or_default(),
                                    )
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
                            .child(secondary_button(tr("modals.cancel"), cancel))
                            .child(
                                primary_button(tr("modals.ok"), commit)
                                    .test_id("goto-submit")
                                    .disabled(move || invalid.get()),
                            ),
                    ),
            )
        },
    )
}
pub(crate) fn select_next() {
    if let Some((_, api)) = crate::projects::local::<EditorTarget>()
        .get_untracked()
        .api()
    {
        api.focus();
        api.run(EditorCommand::SelectNextOccurrence);
    }
}
pub(super) fn marks(split: bool) -> Vec<EditorDecoration> {
    nav::bookmarks(split)
        .into_iter()
        .map(|line| {
            let pos = EditorPosition::new(line.saturating_sub(1), 0);
            let mut gutter = EditorGutterMark::default();
            gutter.placement = EditorGutterPlacement::Lines;
            gutter.class = Some("bg-blue-500".into());
            let mut decoration = EditorDecoration::default();
            decoration.range = EditorRange::new(pos, pos);
            decoration.gutter = Some(gutter);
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
            .child(crate::editor::editor_pane())
            .child(crate::editor::status::controls())
            .child(dialog())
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
        app.press("id:status-unlock")?;
        app.press("id:status-encoding")?;
        app.press("Remove BOM")?;
        app.wait_for("UTF-8")?;
        app.wait_for(r#"Disk "first\r\nsecond\r\nthird""#)?;
        Ok(())
    }
}
