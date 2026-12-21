//! Tip navigation stays in the dialog. Examples never dispatch editor actions.
use crate::{
    controls::{
        command_shortcut_label, icon_button, option_checkbox, primary_button, secondary_button,
    },
    i18n::{tr, tr_string},
    icons::Lucide,
    modals::dialogs::{dialog_footer, dialog_surface},
    projects, store,
    windows::tool_window,
};
use nsh_base::theme;
use nsh_core::{desktop::WindowKind, prelude::*};

struct Tip {
    body: &'static str,
    menu: &'static str,
    action: &'static str,
    rows: &'static [&'static str],
}

const FIRST_HEIGHT: f32 = 631.;
const COMPACT_HEIGHT: f32 = 551.;

impl Tip {
    fn menu_path(&self) -> String {
        if self.menu == "menu.tool_windows" {
            format!("{} → {}", tr("menu.view")(), tr(self.menu)())
        } else {
            tr_string(self.menu)()
        }
    }
}

const TIPS: &[Tip] = &[
    Tip {
        body: "tips.packages",
        menu: "menu.tools",
        action: "menu.open_ohpm",
        rows: &[
            "release.helper",
            "migration.title",
            "source.docs",
            "source.api",
            "device_tools.files",
            "device_tools.mirror",
            "menu.open_ohpm",
        ],
    },
    Tip {
        body: "tips.inspector",
        menu: "menu.tool_windows",
        action: "tabs.inspector",
        rows: &[
            "device_tools.mirror",
            "tabs.hilog",
            "tabs.inspector",
            "tabs.profiler",
        ],
    },
    Tip {
        body: "tips.find",
        menu: "menu.edit",
        action: "menu.find_in_files",
        rows: &[
            "lookup.find",
            "lookup.replace",
            "menu.find_in_files",
            "lookup.files",
        ],
    },
    Tip {
        body: "tips.reopen",
        menu: "menu.file",
        action: "editor.reopen_tab",
        rows: &[
            "menu.save_file",
            "editor.close_tab",
            "editor.reopen_tab",
            "menu.back_welcome",
        ],
    },
    Tip {
        body: "tips.palette",
        menu: "menu.navigate",
        action: "workbench.commands",
        rows: &[
            "source.hierarchy",
            "workbench.everywhere",
            "workbench.commands",
            "workbench.definition",
        ],
    },
    Tip {
        body: "tips.duplicate",
        menu: "menu.edit",
        action: "editing.duplicate",
        rows: &[
            "editing.join",
            "editing.duplicate",
            "editing.duplicate_up",
            "editing.delete",
        ],
    },
];

#[derive(Clone, Default)]
struct Tips {
    open: bool,
    index: usize,
}

fn state() -> Signal<Tips> {
    projects::local()
}
pub(crate) fn is_open() -> bool {
    state().with(|s| s.open)
}
pub(crate) fn show() {
    state().update(|s| s.open = true)
}
fn close() {
    state().update(|s| s.open = false)
}
fn current() -> &'static Tip {
    state().with(|s| &TIPS[s.index])
}
fn back() {
    state().update(|s| s.index = s.index.saturating_sub(1))
}
fn next() {
    state().update(|s| s.index = (s.index + 1) % TIPS.len())
}

// Draw a read-only excerpt so menu labels and shortcuts match the active
// language and keymap, including shortcuts explicitly cleared by the user.
fn example(tip: &'static Tip) -> View {
    let mut menu = view()
        .w_full()
        .flex_col()
        .gap_1()
        .p_1()
        .rounded(px(7.))
        .bg(|| theme().background)
        .border_1()
        .border_color(|| theme().border);
    for &key in tip.rows {
        let active = key == tip.action;
        menu = menu.child(
            view()
                .w_full()
                .h(px(31.))
                .px_2()
                .flex_row()
                .items_center()
                .gap_2()
                .rounded(px(4.))
                .bg(move || crate::controls::item_background(active, false))
                .text_color(move || {
                    if active {
                        crate::controls::item_color(true)
                    } else {
                        theme().foreground
                    }
                })
                .child(text(tr(key)).flex_1().min_w(px(0.)).truncate())
                .child(when(
                    move || !command_shortcut_label(key).is_empty(),
                    move || {
                        text(move || command_shortcut_label(key))
                            .text_size(px(12.))
                            .test_id(key)
                    },
                )),
        );
    }
    view()
        .w_full()
        .flex_col()
        .p_4()
        .gap_2()
        .rounded(px(8.))
        .bg(|| theme().sidebar)
        .child(text(move || tip.menu_path()).font_weight(FontWeight::SEMIBOLD))
        .child(menu)
}

fn feedback(like: bool) -> impl IntoElement {
    let (icon, key) = if like {
        (Lucide::ThumbsUp, "tips.like")
    } else {
        (Lucide::ThumbsDown, "tips.dislike")
    };
    icon_button(
        icon,
        tr(key),
        move || {
            store::editor_pref(|p| p.maintenance.tip_feedback.get(current().action) == Some(&like))
        },
        move || {
            let action = current().action;
            let remove =
                store::editor_pref(|p| p.maintenance.tip_feedback.get(action) == Some(&like));
            store::quick_preference(move |p| {
                if remove {
                    p.maintenance.tip_feedback.remove(action);
                } else {
                    p.maintenance.tip_feedback.insert(action.into(), like);
                }
            });
        },
    )
    .test_id(key)
}

fn content() -> impl IntoElement {
    crate::modals::dismiss_on_escape(close);
    if os().is_desktop() && idiom() != nsh_core::platform::Idiom::Terminal {
        let dialog = nsh_core::element::desktop::current_window();
        // The longer package manager example needs more space. Keep the
        // same window, horizontal bounds and keyboard focus when paging.
        let long = computed(|| state().with(|s| s.index == 0));
        effect(move || {
            dialog.set_bounds(nsh_core::desktop::WindowFrame {
                height: Some(px(if long.get() {
                    FIRST_HEIGHT
                } else {
                    COMPACT_HEIGHT
                })),
                ..Default::default()
            });
        });
    }
    let forward = element_ref();
    nsh_core::element::after_render(move || forward.focus());
    dialog_surface(Lucide::Lightbulb, "tips.title")
        .child(dynamic(|| {
            let tip = current();
            scroll().w_full().min_h(px(0.)).flex_1().child(
                view()
                    .w_full()
                    .flex_col()
                    .px_6()
                    .py_4()
                    .gap_4()
                    .text_size(px(14.))
                    .child(
                        text(move || nsh_core::t!(tip.body, command = tr(tip.action)())).w_full(),
                    )
                    .child(
                        text(move || format!("{} → {}", tip.menu_path(), tr(tip.action)()))
                            .w_full(),
                    )
                    .child(example(tip)),
            )
        }))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                .px_6()
                .py_2()
                .child(text(tr("tips.feedback")).text_size(px(13.)).min_w(px(0.)))
                .child(feedback(true))
                .child(feedback(false)),
        )
        .child(
            dialog_footer()
                .flex_wrap()
                .child(view().flex_1().min_w(px(140.)).child(option_checkbox(
                    "tips.suppress",
                    || store::editor_pref(|p| !p.maintenance.show_tips_on_startup),
                    |off| store::quick_preference(|p| p.maintenance.show_tips_on_startup = !off),
                )))
                .child(secondary_button(tr("modals.close"), close).min_w(px(72.)))
                .child(
                    secondary_button(tr("tips.back"), back)
                        .min_w(px(72.))
                        .test_id("tips.back")
                        .disabled(|| state().with(|s| s.index == 0)),
                )
                .child(
                    primary_button(tr("tips.next"), next)
                        .min_w(px(72.))
                        .element_ref(&forward)
                        .test_id("tips.next"),
                ),
        )
}

pub(crate) fn window() -> impl IntoElement {
    tool_window(
        "ide-tips",
        WindowKind::Dialog,
        (546., FIRST_HEIGHT),
        tr_string("tips.title"),
        is_open,
        |open| {
            if !open {
                close()
            }
        },
        content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench;
    use nsh_engine::{EngineConfig, Size};
    use nsh_testing::Headless;
    use std::time::Duration;

    #[component]
    fn Harness() -> impl IntoElement {
        projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        store::seed_plugin_editor_arkts("keep my text");
        let mut keys = open_deveco_core::KeymapSettings::default();
        let overrides = keys.overrides.entry(keys.preset).or_default();
        overrides.insert("menu.find_in_files".into(), "ctrl+alt+8".into());
        overrides.insert("editor.reopen_tab".into(), String::new());
        workbench::apply_keymap(keys);
        let open = element_ref();
        nsh_core::element::after_render(move || open.focus());
        view()
            .size_full()
            .flex_col()
            .child(secondary_button("Tips", workbench::action("tips.title").run).element_ref(&open))
            .child(text(|| {
                format!(
                    "{:?} {}",
                    store::active_file_index(),
                    store::plugin_file(0).unwrap().content.unwrap()
                )
            }))
            .child(window())
    }

    #[test]
    fn keyboard_navigation_uses_current_bindings_and_leaves_the_editor_intact() -> Result<(), String>
    {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.environment.os = nsh_core::platform::Os::MacOs;
        config.viewport = Size::new(px(1160.), px(740.));
        let mut ui = Headless::start(config).unwrap();
        ui.wait_for("Tips")?;
        assert_eq!(ui.screen().count("id:tips.next")?, 0);
        ui.press_key("enter")?;
        ui.wait_for("id:tips.next")?;
        assert!(!ui.screen().enabled("id:tips.back")?);
        ui.wait_for("text:/OHPM library/")?;
        let size = ui.window_state("ide-tips-8")?.unwrap().bounds.size;
        assert_eq!(size, Size::new(px(546.), px(FIRST_HEIGHT)));
        ui.press_key("enter")?;
        ui.wait_for("text:/View → Tool Windows → ArkUI Inspector/")?;
        let second = ui.window_state("ide-tips-8")?.unwrap();
        assert_eq!(
            second.bounds.size,
            Size::new(size.width, px(COMPACT_HEIGHT))
        );
        assert!(second.focused);
        ui.press("id:tips.back")?;
        ui.wait_for("text:/OHPM library/")?;
        assert_eq!(ui.window_state("ide-tips-8")?.unwrap().bounds.size, size);
        assert!(!ui.screen().enabled("id:tips.back")?);
        ui.press("id:tips.next")?;
        ui.wait_for("text:/View → Tool Windows → ArkUI Inspector/")?;
        ui.press("id:tips.next")?;
        ui.wait_for("text:/Choose .*Find in Files/")?;
        assert!(ui.screen().enabled("id:tips.back")?);
        ui.wait_for("id:menu.find_in_files")?;
        ui.wait_for("text:/8$/")?;
        ui.press("id:tips.next")?;
        ui.wait_for("text:/Closed a tab/")?;
        assert_eq!(ui.screen().count("id:editor.reopen_tab")?, 0);
        ui.press("id:tips.back")?;
        ui.wait_for("text:/Choose .*Find in Files/")?;
        ui.press_key("escape")?;
        ui.wait_for_gone("id:tips.next", Duration::from_secs(1))?;
        ui.wait_for("Some(0) keep my text")?;
        ui.press("Tips")?;
        ui.wait_for("id:tips.next")?;
        ui.press("Close")?;
        ui.wait_for_gone("id:tips.next", Duration::from_secs(1))?;
        ui.wait_for("Some(0) keep my text")
    }
}
