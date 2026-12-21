//! Name the current tool window arrangement without editing the project session.
use crate::{
    controls::{hint_tooltip, primary_button, secondary_button, selected_input, viewport},
    i18n::tr,
    store::layouts,
};
use nsh_base::theme;
use nsh_core::{
    desktop::{
        TitleBarOptions, TitleBarStyle, WindowAttributes, WindowFrame, WindowFrameStyle, WindowKind,
    },
    prelude::*,
};

const WIDTH: f32 = 360.;
const HEIGHT: f32 = 143.;
const ERROR_HEIGHT: f32 = 184.;

#[derive(Default)]
struct NewLayout(bool);

pub(crate) fn is_open() -> bool {
    crate::projects::local::<NewLayout>().with(|dialog| dialog.0)
}

pub(crate) fn open() {
    crate::projects::local::<NewLayout>().set(NewLayout(true));
}

fn close() {
    let target = crate::plugins::EditorTarget::active();
    crate::projects::local::<NewLayout>().set(NewLayout(false));
    crate::projects::after_render(move || {
        if !crate::modals::is_open() {
            target.focus_source();
        }
    });
}

fn resize(expanded: bool) {
    if !super::inline_host() && os().is_desktop() && idiom() != nsh_core::platform::Idiom::Terminal
    {
        nsh_core::element::desktop::current_window().set_bounds(WindowFrame {
            height: Some(px(if expanded { ERROR_HEIGHT } else { HEIGHT })),
            ..Default::default()
        });
    }
}

pub(crate) fn window() -> impl IntoElement {
    let mut attrs = WindowAttributes::default();
    attrs.resizable = Some(false);
    attrs.min_size = Some(Some(nsh_core::geometry::Size::new(px(WIDTH), px(HEIGHT))));
    // Keep the system close button and disabled minimize/maximize controls.
    if os() == nsh_core::platform::Os::MacOs {
        let mut title = TitleBarOptions::default();
        title.style = TitleBarStyle::Hidden;
        title.height = Some(px(28.));
        attrs.title_bar = Some(title);
        attrs.frame = Some(WindowFrameStyle::Default);
    }
    super::tool_window(
        "new-layout",
        WindowKind::Dialog,
        (WIDTH, HEIGHT),
        || nsh_core::t!("layouts.new"),
        is_open,
        |open| {
            if !open {
                close()
            }
        },
        content,
    )
    .restore_bounds(false)
    .attributes(attrs)
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let name = signal(String::new());
    let error = signal(String::new());
    let (field, input) = selected_input(String::new(), 0);
    // A native menu can leave the editor's text input active until the
    // dialog mounts. Route the first keystroke to the layout name.
    nsh_core::element::after_render(move || field.focus());
    let empty = move || name.with(|name| name.trim().is_empty());
    let save = move || {
        if empty() {
            field.focus();
            return;
        }
        match layouts::save_as(&name.get_untracked()) {
            Ok(()) => close(),
            Err(message) => {
                error.set(message);
                resize(true);
                field.focus();
            }
        }
    };
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().background)
        .child(
            nsh_base::title_bar()
                .w_full()
                .h(px(28.))
                .flex_shrink_0()
                .child(
                    viewport::centered_title().child(
                        text(tr("layouts.new"))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(|| theme().muted_foreground)
                            .truncate(),
                    ),
                ),
        )
        .child(
            view()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .pt(px(8.))
                .px_3()
                .child(
                    text(tr("layouts.name"))
                        .text_size(px(13.))
                        .h(px(19.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    view().w_full().px(px(2.)).pt(px(6.)).child(
                        input
                            .test_id("layouts.name")
                            .label(tr("layouts.name"))
                            .w_full()
                            .h(px(30.))
                            .text_size(px(13.))
                            .focus(|s| s.border_2().border_color(|| theme().ring))
                            .value(move || name.get())
                            .on_change(move |value: &str| {
                                name.set(value.to_owned());
                                if !error.get_untracked().is_empty() {
                                    error.set(String::new());
                                    resize(false);
                                }
                            })
                            .submit_behavior(SubmitBehavior::Submit)
                            .on_submit(move |_: &str| save()),
                    ),
                )
                .child(when(
                    move || !error.get().is_empty(),
                    move || {
                        text(move || error.get())
                            .test_id("layouts.error")
                            .mt(px(16.))
                            .text_size(px(13.))
                            .text_color(|| theme().destructive)
                            .truncate()
                            .tooltip(hint_tooltip(move || SharedString::from(error.get())))
                    },
                )),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .flex_shrink_0()
                .justify_end()
                .pr(px(15.))
                .pb(px(11.))
                .gap_3()
                .child(
                    secondary_button(tr("modals.cancel"), close)
                        .test_id("layouts.cancel")
                        .min_w(px(72.)),
                )
                .child(
                    primary_button(tr("layouts.save"), save)
                        .test_id("layouts.save")
                        .min_w(px(72.))
                        .disabled(empty),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app_menu, store, workbench};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn LayoutWindow() -> impl IntoElement {
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::LanguageOption::En);
        crate::plugins::initialize();
        store::seed_plugin_editor_arkts("alpha");
        workbench::apply_keymap(Default::default());
        workbench::bind(false);
        view()
            .size_full()
            .flex_col()
            .child(
                super::super::project_page()
                    .flex_col()
                    .child(app_menu::expanded_menu())
                    .child(secondary_button("Toggle tools", store::toggle_left_sidebar))
                    .child(secondary_button("Source", || {
                        crate::plugins::EditorTarget::Primary.focus_source()
                    }))
                    .child(text(|| {
                        format!("Tool visible {}", store::show_left_sidebar())
                    }))
                    .child(text(|| {
                        let library = layouts::entries();
                        format!("Active {:?} of {}", library.active, library.names.len())
                    }))
                    .child(text(|| {
                        format!("Buffer {:?}", store::active_content().as_str())
                    }))
                    .child(crate::editor::editor_pane()),
            )
            .child(window())
    }

    fn start() -> Headless {
        let mut config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LayoutWindow>());
        config.environment.os = nsh_core::platform::Os::Windows;
        config.viewport = nsh_engine::Size::new(px(1440.), px(840.));
        Headless::start(config).expect("layout window")
    }

    fn choose(app: &mut Headless, path: &[&str]) -> Result<(), String> {
        for label in ["Window", "Layouts"]
            .into_iter()
            .chain(path.iter().copied())
        {
            app.wait_for(label)?;
            app.press(label)?;
        }
        Ok(())
    }

    const SAVE_AS: &str = "Save Current Layout as New…";

    #[test]
    fn named_layouts_validate_on_submit_and_restore_via_menu_or_keyboard() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        app.press("Toggle tools")?;
        app.wait_for("Tool visible false")?;
        choose(&mut app, &[SAVE_AS])?;
        app.wait_for("id:layouts.name")?;
        assert!(!app.screen().enabled("id:layouts.save")?);
        app.press_key("space")?;
        assert!(!app.screen().enabled("id:layouts.save")?);
        app.clear("id:layouts.name")?;
        app.type_text("id:layouts.name", "Custom")?;
        assert!(app.screen().enabled("id:layouts.save")?);
        assert_eq!(app.screen().count("id:layouts.error")?, 0);
        app.press_key("enter")?;
        app.wait_for("A layout with this name already exists")?;
        assert!(app.screen().enabled("id:layouts.save")?);
        app.press_key("x")?;
        assert_eq!(app.screen().input_text("id:layouts.name")?, Some("Customx"));
        app.press_key("enter")?;
        app.wait_for("Active Some(2) of 2")?;
        choose(&mut app, &["Default"])?;
        app.wait_for("Active Some(0) of 2")?;
        app.wait_for("Tool visible true")?;
        choose(&mut app, &["Customx", "Apply"])?;
        app.wait_for("Tool visible false")?;
        app.press("Toggle tools")?;
        app.wait_for("Tool visible true")?;
        app.press_key("shift+f12")?;
        app.wait_for("Tool visible false")?;
        app.wait_for("Active Some(2) of 2")
    }

    #[test]
    fn named_layouts_escape_preserves_unsaved_layout_and_returns_to_the_editor()
    -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        app.press("Toggle tools")?;
        app.press("Source")?;
        app.press_key("a")?;
        app.wait_for(r#"Buffer "aalpha""#)?;
        choose(&mut app, &[SAVE_AS])?;
        app.wait_for("id:layouts.name")?;
        app.press_key("x")?;
        assert_eq!(app.screen().input_text("id:layouts.name")?, Some("x"));
        app.wait_for(r#"Buffer "aalpha""#)?;
        app.press_key("shift+f12")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:layouts.name", Duration::from_secs(1))?;
        app.wait_for("Active Some(1) of 1")?;
        app.wait_for("Tool visible false")?;
        app.press_key("z")?;
        app.wait_for(r#"Buffer "azalpha""#)
    }
}
