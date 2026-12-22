//! Name and manage tool window arrangements without editing the project session.
use crate::{
    controls::{
        hint_tooltip, lucide_icon, primary_button, secondary_button, selected_input, viewport,
    },
    i18n::tr,
    icons::Lucide,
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
const DELETE_HEIGHT: f32 = 128.;
const DELETE_ERROR_HEIGHT: f32 = 176.;

#[derive(Default)]
struct NewLayout(bool);

#[derive(Clone)]
struct RenameTarget {
    id: u64,
    name: String,
    origin: viewport::InputFocus,
}

#[derive(Clone, Default)]
struct RenameLayout(Option<RenameTarget>);

#[derive(Clone, Default)]
struct DeleteLayout(Option<(u64, String, viewport::InputFocus)>);

fn new_open() -> bool {
    crate::projects::local::<NewLayout>().with(|dialog| dialog.0)
}

fn rename_open() -> bool {
    crate::projects::local::<RenameLayout>().with(|dialog| dialog.0.is_some())
}

fn delete_open() -> bool {
    crate::projects::local::<DeleteLayout>().with(|dialog| dialog.0.is_some())
}

pub(crate) fn is_open() -> bool {
    new_open() || rename_open() || delete_open()
}

pub(crate) fn open() {
    if !is_open() {
        crate::projects::local::<NewLayout>().set(NewLayout(true));
    }
}

pub(crate) fn open_rename(id: u64) {
    if is_open() {
        return;
    }
    match layouts::rename_target(id) {
        Ok(name) => {
            let origin = viewport::InputFocus::capture();
            crate::projects::local::<RenameLayout>().set(RenameLayout(Some(RenameTarget {
                id,
                name,
                origin,
            })));
        }
        Err(message) => layouts::report(message),
    }
}

pub(crate) fn confirm_delete(id: u64) {
    if is_open() {
        return;
    }
    match layouts::deletion_name(id) {
        Ok(name) => {
            let origin = viewport::InputFocus::capture();
            crate::projects::local::<DeleteLayout>().set(DeleteLayout(Some((id, name, origin))));
        }
        Err(message) => layouts::report(message),
    }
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

fn close_rename() {
    let dialog = crate::projects::local::<RenameLayout>();
    let Some(origin) = dialog.with_untracked(|d| d.0.as_ref().map(|row| row.origin)) else {
        return;
    };
    crate::projects::after_render(move || {
        if crate::projects::active() && !crate::modals::is_open() {
            origin.restore();
        }
    });
    dialog.set(RenameLayout(None));
}

fn close_delete() {
    let dialog = crate::projects::local::<DeleteLayout>();
    let Some(origin) = dialog.with_untracked(|d| d.0.as_ref().map(|row| row.2)) else {
        return;
    };
    crate::projects::after_render(move || {
        if crate::projects::active() && !crate::modals::is_open() {
            origin.restore();
        }
    });
    dialog.set(DeleteLayout(None));
}

fn resize_dialog(height: f32) {
    if !super::inline_host() && os().is_desktop() && idiom() != nsh_core::platform::Idiom::Terminal
    {
        nsh_core::element::desktop::current_window().set_bounds(WindowFrame {
            height: Some(px(height)),
            ..Default::default()
        });
    }
}

fn dialog_attributes(height: f32) -> WindowAttributes {
    let mut attrs = WindowAttributes::default();
    attrs.resizable = Some(false);
    attrs.min_size = Some(Some(nsh_core::geometry::Size::new(px(WIDTH), px(height))));
    // Keep the system close button and disabled minimize/maximize controls.
    if os() == nsh_core::platform::Os::MacOs {
        let mut title = TitleBarOptions::default();
        title.style = TitleBarStyle::Hidden;
        title.height = Some(px(28.));
        attrs.title_bar = Some(title);
        attrs.frame = Some(WindowFrameStyle::Default);
    }
    attrs
}

pub(crate) fn windows() -> [AnyElement; 3] {
    [
        new_window().into_element(),
        rename_window().into_element(),
        delete_window().into_element(),
    ]
}

fn new_window() -> impl IntoElement {
    super::tool_window(
        "new-layout",
        WindowKind::Dialog,
        (WIDTH, HEIGHT),
        || nsh_core::t!("layouts.new"),
        new_open,
        |open| {
            if !open {
                close()
            }
        },
        content,
    )
    .restore_bounds(false)
    .attributes(dialog_attributes(HEIGHT))
}

fn rename_window() -> impl IntoElement {
    super::tool_window(
        "rename-layout",
        WindowKind::Dialog,
        (WIDTH, HEIGHT),
        || nsh_core::t!("layouts.rename_title"),
        rename_open,
        |open| {
            if !open {
                close_rename()
            }
        },
        rename_content,
    )
    .restore_bounds(false)
    .attributes(dialog_attributes(HEIGHT))
}

fn delete_window() -> impl IntoElement {
    super::tool_window(
        "delete-layout",
        WindowKind::Dialog,
        (WIDTH, DELETE_HEIGHT),
        || nsh_core::t!("modals.delete"),
        delete_open,
        |open| {
            if !open {
                close_delete()
            }
        },
        delete_content,
    )
    .restore_bounds(false)
}

fn name_content(
    title_key: &'static str,
    button_key: &'static str,
    initial: String,
    end: u32,
    submit: impl Fn(&str) -> Result<(), String> + Clone + 'static,
    close: fn(),
) -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    let name = signal(initial.clone());
    let error = signal(String::new());
    let (field, input) = selected_input(initial, end);
    // A native menu can leave the editor's text input active until the
    // dialog mounts. Route the first keystroke to the layout name.
    nsh_core::element::after_render(move || field.focus());
    let empty = move || name.with(|name| name.trim().is_empty());
    let save = move || {
        if empty() {
            field.focus();
            return;
        }
        match submit(&name.get_untracked()) {
            Ok(()) => close(),
            Err(message) => {
                error.set(message);
                resize_dialog(ERROR_HEIGHT);
                field.focus();
            }
        }
    };
    let submit_by_key = save.clone();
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
                        text(tr(title_key))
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
                                    resize_dialog(HEIGHT);
                                }
                            })
                            .submit_behavior(SubmitBehavior::Submit)
                            .on_submit(move |_: &str| submit_by_key()),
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
                    primary_button(tr(button_key), save)
                        .test_id("layouts.save")
                        .min_w(px(72.))
                        .disabled(empty),
                ),
        )
}

fn content() -> impl IntoElement {
    name_content(
        "layouts.new",
        "layouts.save",
        String::new(),
        0,
        layouts::save_as,
        close,
    )
}

fn rename_content() -> impl IntoElement {
    let Some(target) = crate::projects::local::<RenameLayout>().with_untracked(|d| d.0.clone())
    else {
        return view().into_element();
    };
    let id = target.id;
    let expected = target.name.clone();
    let end = target.name.encode_utf16().count() as u32;
    name_content(
        "layouts.rename_title",
        "layouts.rename_confirm",
        target.name,
        end,
        move |name| layouts::rename(id, &expected, name),
        close_rename,
    )
    .into_element()
}

fn delete_content() -> impl IntoElement {
    let Some((id, name, _)) =
        crate::projects::local::<DeleteLayout>().with_untracked(|dialog| dialog.0.clone())
    else {
        return view().into_element();
    };
    crate::modals::dismiss_on_escape(close_delete);
    let error = signal(String::new());
    let cancel = element_ref();
    nsh_core::element::after_render(move || cancel.focus());
    let prompt = nsh_core::t!("layouts.confirm_delete", name = name.as_str());
    let expected = name.clone();
    let stale = move || layouts::deletion_name(id).as_ref() != Ok(&expected);
    let confirm = move || match layouts::delete(id, &name) {
        Ok(()) => close_delete(),
        Err(message) => {
            error.set(message);
            resize_dialog(DELETE_ERROR_HEIGHT);
            cancel.focus();
        }
    };
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().background)
        .child(
            view()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .flex_row()
                .pt(px(17.))
                .px_4()
                .gap_3()
                .child(lucide_icon(Lucide::CircleQuestionMark, 24., || {
                    color(theme().primary)
                }))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_col()
                        .child(
                            nsh_base::title_bar().h(px(22.)).flex_shrink_0().child(
                                text(tr("modals.delete"))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(14.))
                                    .text_color(|| theme().foreground),
                            ),
                        )
                        .child(
                            scroll().w_full().flex_1().min_h(px(0.)).child(
                                view()
                                    .w_full()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        text(prompt)
                                            .test_id("layouts.delete_prompt")
                                            .w_full()
                                            .text_size(px(13.))
                                            .text_color(|| theme().foreground),
                                    )
                                    .child(when(
                                        move || !error.get().is_empty(),
                                        move || {
                                            text(move || error.get())
                                                .test_id("layouts.delete_error")
                                                .w_full()
                                                .text_size(px(13.))
                                                .text_color(|| theme().destructive)
                                        },
                                    )),
                            ),
                        ),
                ),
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
                    secondary_button(tr("modals.cancel"), close_delete)
                        .element_ref(&cancel)
                        .test_id("layouts.delete_cancel")
                        .min_w(px(72.)),
                )
                .child(
                    primary_button(tr("modals.delete"), confirm)
                        .disabled(stale)
                        .test_id("layouts.delete_confirm")
                        .min_w(px(72.)),
                ),
        )
        .into_element()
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
                    .child(crate::controls::text_field().test_id("origin"))
                    .child(secondary_button("Toggle tools", store::toggle_left_sidebar))
                    .child(secondary_button("Source", || {
                        crate::plugins::EditorTarget::Primary.focus_source()
                    }))
                    .child(secondary_button("External change", || {
                        let project = crate::services::app_services().project;
                        let mut external = project.load_layouts().unwrap().unwrap();
                        external.active = 1;
                        project.save_layouts(&external).unwrap().unwrap();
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
            .children(windows())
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
    const DELETE: &str = "Delete…";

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
    fn save_changes_updates_only_the_active_layout() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        choose(&mut app, &[SAVE_AS])?;
        app.wait_for("id:layouts.name")?;
        app.type_text("id:layouts.name", "Review")?;
        app.press_key("enter")?;
        app.wait_for("Active Some(2) of 2")?;
        app.press("Toggle tools")?;
        app.wait_for("Tool visible false")?;

        choose(&mut app, &["Review", "Save Changes"])?;
        app.wait_for("Tool visible false")?;
        choose(&mut app, &["Default"])?;
        app.wait_for("Active Some(0) of 2")?;
        app.wait_for("Tool visible true")?;
        choose(&mut app, &["Custom", "Apply"])?;
        app.wait_for("Active Some(1) of 2")?;
        app.wait_for("Tool visible true")?;
        choose(&mut app, &["Review", "Apply"])?;
        app.wait_for("Active Some(2) of 2")?;
        app.wait_for("Tool visible false")
    }

    fn open_save_changes_from_keyboard(app: &mut Headless) -> Result<(), String> {
        choose(app, &["Default"])?;
        app.wait_for("Active Some(0) of 1")?;
        choose(app, &["Custom", "Apply"])?;
        app.wait_for("Active Some(1) of 1")?;
        app.wait_for("Tool visible true")?;
        app.press("Toggle tools")?;
        app.wait_for("Tool visible false")?;
        app.type_text("id:origin", "a")?;
        app.press_key("shift+tab")?;
        app.press_key("shift+tab")?;
        app.press_key("enter")?;
        app.wait_for("Layouts")?;
        app.press_key("home")?;
        app.press_key("down")?;
        app.press_key("down")?;
        app.press_key("right")?;
        app.wait_for("Default")?;
        app.press_key("down")?;
        app.press_key("right")?;
        app.wait_for("Save Changes")?;
        app.press_key("down")
    }

    #[test]
    fn save_changes_is_reachable_from_the_keyboard() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        open_save_changes_from_keyboard(&mut app)?;
        app.press_key("enter")?;
        app.wait_for("Tool visible false")?;

        choose(&mut app, &["Default"])?;
        app.wait_for("Active Some(0) of 1")?;
        app.wait_for("Tool visible true")?;
        choose(&mut app, &["Custom", "Apply"])?;
        app.wait_for("Active Some(1) of 1")?;
        app.wait_for("Tool visible false")
    }

    #[test]
    fn rename_keeps_selection_and_dock_state_and_validates_before_saving() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        app.press("Toggle tools")?;
        app.wait_for("Tool visible false")?;

        choose(&mut app, &["Custom", "Rename"])?;
        app.wait_for("id:layouts.name")?;
        assert_eq!(app.screen().input_text("id:layouts.name")?, Some("Custom"));
        app.press_key("x")?;
        assert_eq!(app.screen().input_text("id:layouts.name")?, Some("x"));
        app.press_key("escape")?;
        app.wait_for_gone("id:layouts.name", Duration::from_secs(1))?;
        app.wait_for("Active Some(1) of 1")?;
        app.wait_for("Tool visible false")?;

        choose(&mut app, &[SAVE_AS])?;
        app.wait_for("id:layouts.name")?;
        app.type_text("id:layouts.name", "Review")?;
        app.press_key("enter")?;
        app.wait_for("Active Some(2) of 2")?;

        choose(&mut app, &["Custom", "Apply"])?;
        app.wait_for("Active Some(1) of 2")?;
        app.wait_for("Tool visible true")?;
        choose(&mut app, &["Custom", "Rename"])?;
        app.wait_for("id:layouts.name")?;
        app.clear("id:layouts.name")?;
        assert!(!app.screen().enabled("id:layouts.save")?);
        app.type_text("id:layouts.name", "Renamed")?;
        app.press_key("enter")?;
        app.wait_for("Active Some(1) of 2")?;
        app.wait_for("Tool visible true")?;

        choose(&mut app, &["Renamed", "Rename"])?;
        app.wait_for("id:layouts.name")?;
        app.clear("id:layouts.name")?;
        app.type_text("id:layouts.name", "Review")?;
        app.press_key("enter")?;
        app.wait_for("A layout with this name already exists")?;
        assert_eq!(app.screen().input_text("id:layouts.name")?, Some("Review"));
        assert!(app.screen().enabled("id:layouts.save")?);
        app.press_key("x")?;
        assert_eq!(app.screen().input_text("id:layouts.name")?, Some("Reviewx"));
        app.press("id:layouts.cancel")?;
        app.wait_for_gone("id:layouts.name", Duration::from_secs(1))?;
        app.wait_for("Active Some(1) of 2")?;

        choose(&mut app, &["Review", "Apply"])?;
        app.wait_for("Active Some(2) of 2")?;
        app.wait_for("Tool visible false")?;
        choose(&mut app, &["Review", "Rename"])?;
        app.wait_for("id:layouts.name")?;
        app.clear("id:layouts.name")?;
        app.type_text("id:layouts.name", "Final")?;
        app.press_key("enter")?;
        app.wait_for("Active Some(2) of 2")?;
        app.wait_for("Tool visible false")?;
        choose(&mut app, &["Renamed", "Apply"])?;
        app.wait_for("Active Some(1) of 2")?;
        app.wait_for("Tool visible true")?;
        choose(&mut app, &["Final", "Apply"])?;
        app.wait_for("Active Some(2) of 2")?;
        app.wait_for("Tool visible false")
    }

    #[test]
    fn rename_cancel_and_escape_preserve_the_layout_and_restore_focus() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        app.type_text("id:origin", "a")?;
        let mut typed = String::from("a");
        for way in ["cancel", "escape", "native"] {
            choose(&mut app, &["Custom", "Rename"])?;
            app.wait_for("id:layouts.name")?;
            app.press_key("x")?;
            assert_eq!(app.screen().input_text("id:layouts.name")?, Some("x"));
            match way {
                "cancel" => app.press("id:layouts.cancel")?,
                "escape" => app.press_key("escape")?,
                "native" => app.press_window_close("rename-layout")?,
                _ => unreachable!(),
            }
            app.wait_for_gone("id:layouts.name", Duration::from_secs(1))?;
            app.wait_for("Active Some(1) of 1")?;
            app.press_key("z")?;
            typed.push('z');
            assert_eq!(app.screen().input_text("id:origin")?, Some(typed.as_str()));
        }
        choose(&mut app, &["Custom"])?;
        app.wait_for("Rename")?;
        app.press_key("escape")?;
        app.wait_for_gone("Rename", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Custom", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Layouts", Duration::from_secs(1))?;
        app.press_key("q")?;
        assert_eq!(
            app.screen().input_text("id:origin")?,
            Some(format!("{typed}q").as_str())
        );
        app.wait_for("Active Some(1) of 1")
    }

    #[test]
    fn rename_by_keyboard_opens_from_layouts_menu() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        choose(&mut app, &["Default"])?;
        app.wait_for("Active Some(0) of 1")?;
        app.type_text("id:origin", "a")?;
        app.press_key("shift+tab")?;
        app.press_key("shift+tab")?;
        app.press_key("enter")?;
        app.wait_for("Layouts")?;
        app.press_key("home")?;
        app.press_key("down")?;
        app.press_key("down")?;
        app.press_key("right")?;
        app.wait_for("Default")?;
        app.press_key("down")?;
        app.press_key("right")?;
        app.wait_for("Rename")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("id:layouts.name")?;
        assert_eq!(app.screen().input_text("id:layouts.name")?, Some("Custom"));
        app.press_key("escape")?;
        app.wait_for_gone("id:layouts.name", Duration::from_secs(1))?;
        app.wait_for("Active Some(0) of 1")?;
        app.press_key("b")?;
        assert_eq!(app.screen().input_text("id:origin")?, Some("ab"));
        app.wait_for(r#"Buffer "alpha""#)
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

    #[test]
    fn delete_is_disabled_for_active_layout_and_cancellation_returns_to_the_editor()
    -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        choose(&mut app, &["Custom"])?;
        app.wait_for(DELETE)?;
        assert!(!app.screen().enabled(DELETE)?);
        app.press_key("escape")?;
        app.wait_for_gone(DELETE, Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Default", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Layouts", Duration::from_secs(1))?;
        assert_eq!(app.screen().count("id:layouts.delete_prompt")?, 0);

        choose(&mut app, &[SAVE_AS])?;
        app.wait_for("id:layouts.name")?;
        app.type_text("id:layouts.name", "Review")?;
        app.press_key("enter")?;
        app.wait_for("Active Some(2) of 2")?;

        choose(&mut app, &["Review"])?;
        app.wait_for(DELETE)?;
        assert!(!app.screen().enabled(DELETE)?);
        app.press_key("escape")?;
        app.wait_for_gone(DELETE, Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Default", Duration::from_secs(1))?;
        app.press_key("escape")?;
        app.wait_for_gone("Layouts", Duration::from_secs(1))?;

        // Cancelling from Cancel, Escape, Enter (safe default), or native close
        // keeps every layout intact and restores editor focus.
        app.press("Source")?;
        app.press_key("a")?;
        app.wait_for(r#"Buffer "aalpha""#)?;
        let mut typed = String::from("a");
        for way in ["cancel", "escape", "enter", "native"] {
            choose(&mut app, &["Custom", DELETE])?;
            app.wait_for("id:layouts.delete_prompt")?;
            app.wait_for(r#"Delete layout "Custom"?"#)?;
            match way {
                "cancel" => app.press("id:layouts.delete_cancel")?,
                "escape" => app.press_key("escape")?,
                "enter" => app.press_key("enter")?,
                "native" => app.press_window_close("delete-layout")?,
                _ => unreachable!(),
            }
            app.wait_for_gone("id:layouts.delete_prompt", Duration::from_secs(1))?;
            app.wait_for("Active Some(2) of 2")?;
            app.press_key("z")?;
            typed.push('z');
            app.wait_for(&format!(r#"Buffer "{typed}alpha""#))?;
        }

        // Confirm via keyboard (Tab to Delete, then Enter) deletes only Custom.
        choose(&mut app, &["Custom", DELETE])?;
        app.wait_for("id:layouts.delete_prompt")?;
        app.press_key("tab")?;
        app.press_key("enter")?;
        app.wait_for_gone("id:layouts.delete_prompt", Duration::from_secs(1))?;
        app.wait_for("Active Some(2) of 1")?;

        // Switching to Default makes the last named layout deletable as well.
        choose(&mut app, &["Default"])?;
        app.wait_for("Active Some(0) of 1")?;
        choose(&mut app, &["Review", DELETE])?;
        app.wait_for(r#"Delete layout "Review"?"#)?;
        app.press("id:layouts.delete_confirm")?;
        app.wait_for_gone("id:layouts.delete_prompt", Duration::from_secs(1))?;
        app.wait_for("Active Some(0) of 0")?;
        app.press_key("q")?;
        app.wait_for(&format!(r#"Buffer "{typed}qalpha""#))
    }

    #[test]
    fn delete_by_keyboard_can_be_cancelled_from_the_layouts_menu() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        choose(&mut app, &["Default"])?;
        app.wait_for("Active Some(0) of 1")?;
        // The first field follows the Window and Help menu triggers.
        app.type_text("id:origin", "a")?;
        app.press_key("shift+tab")?;
        app.press_key("shift+tab")?;
        app.press_key("enter")?;
        app.wait_for("Layouts")?;
        app.press_key("home")?;
        app.press_key("down")?;
        app.press_key("down")?;
        app.press_key("right")?;
        app.wait_for("Default")?;
        app.press_key("down")?;
        app.press_key("right")?;
        app.wait_for(DELETE)?;
        app.press_key("down")?;
        app.press_key("down")?;
        app.press_key("enter")?;
        app.wait_for("id:layouts.delete_prompt")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:layouts.delete_prompt", Duration::from_secs(1))?;
        app.wait_for("Active Some(0) of 1")
    }

    #[test]
    fn escape_restores_the_input_that_owned_the_caret() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        choose(&mut app, &["Default"])?;
        app.wait_for("Active Some(0) of 1")?;
        app.type_text("id:origin", "a")?;
        choose(&mut app, &["Custom", DELETE])?;
        app.wait_for("id:layouts.delete_prompt")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:layouts.delete_prompt", Duration::from_secs(1))?;
        app.press_key("b")?;
        assert_eq!(app.screen().input_text("id:origin")?, Some("ab"));
        app.wait_for(r#"Buffer "alpha""#)
    }

    #[test]
    fn delete_dialog_reports_conflicts_without_dropping_layouts() -> Result<(), String> {
        let mut app = start();
        app.wait_for("Active Some(1) of 1")?;
        choose(&mut app, &[SAVE_AS])?;
        app.wait_for("id:layouts.name")?;
        app.type_text("id:layouts.name", "Review")?;
        app.press_key("enter")?;
        app.wait_for("Active Some(2) of 2")?;

        app.press("External change")?;
        choose(&mut app, &["Custom", DELETE])?;
        app.wait_for("id:layouts.delete_prompt")?;
        app.press("id:layouts.delete_confirm")?;
        app.wait_for("id:layouts.delete_error")?;
        app.wait_for("Layouts changed elsewhere. List refreshed. Try again.")?;
        assert!(!app.screen().enabled("id:layouts.delete_confirm")?);
        app.press("id:layouts.delete_cancel")?;
        app.wait_for_gone("id:layouts.delete_prompt", Duration::from_secs(1))?;
        app.wait_for("Active Some(1) of 2")
    }
}
