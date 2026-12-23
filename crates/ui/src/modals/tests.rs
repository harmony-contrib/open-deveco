//! Exercise the same keyboard handler as workbench commands. A state check
//! alone would miss a binding that captured the wrong project owner.
use crate::{
    controls::secondary_button,
    editor::compare,
    store::{
        self, emulator,
        tree_ops::{self, Edit},
    },
    welcome, windows,
};
use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root, Size};
use nsh_testing::Headless;
use std::time::Duration;

pub(crate) fn shortcut_probe() -> impl IntoElement {
    let hits = signal(0);
    for key in ["mod+s", "mod+w", "mod+p"] {
        crate::bind_main_shortcut(key, move || hits.update(|n| *n += 1));
    }
    text(move || format!("Guard {} hits {}", super::is_open(), hits.get()))
}

pub(crate) fn check_blocked(app: &mut Headless) -> Result<(), String> {
    app.wait_for("Guard true hits 0")?;
    for key in ["mod+s", "mod+w", "mod+p"] {
        app.press_key(key)?;
    }
    app.wait_for("Guard true hits 0")
}

pub(crate) fn check_released(app: &mut Headless) -> Result<(), String> {
    app.wait_for("Guard false hits 0")?;
    app.press_key("mod+s")?;
    app.wait_for("Guard false hits 1")
}

fn init() {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
    crate::plugins::initialize();
}

#[component]
fn Files() -> impl IntoElement {
    init();
    store::seed_sample_workspace_tree();
    let mut body = view()
        .relative()
        .size_full()
        .flex_col()
        .child(shortcut_probe());
    for (label, edit) in [
        ("Rename entry", Edit::Rename),
        ("Move entry", Edit::Move),
        ("Copy entry", Edit::Duplicate),
    ] {
        body = body.child(secondary_button(label, move || {
            tree_ops::begin(&"tools".into(), edit);
        }));
    }
    body.child(secondary_button("Compare", || {
        compare::compare_paths("left.ets".into(), "right.ets".into());
    }))
    .child(secondary_button("Close compare", store::close_active_tab))
    .child(text(|| format!("Compare open {}", compare::open_count())))
    .child(crate::panels::project_tree::left_explorer_panel())
    .child(compare::compare_modal())
}

#[test]
fn all_tree_edits_and_comparisons_release_commands_after_escape() -> Result<(), String> {
    let mut app =
        Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Files>())).unwrap();
    for trigger in ["Rename entry", "Move entry", "Copy entry"] {
        let target = "id:tree-edit";
        app.wait_for(trigger)?;
        app.press(trigger)?;
        app.wait_for(target)?;
        check_blocked(&mut app)?;
        app.press_key("escape")?;
        app.wait_for_gone(target, Duration::from_secs(1))?;
        app.wait_for("Guard false hits 0")?;
    }
    // Comparisons are editor tabs, not modal dialogs: commands stay usable.
    app.wait_for("Compare open 0")?;
    app.wait_for("Compare")?;
    app.press("Compare")?;
    app.wait_for("Compare open 1")?;
    app.wait_for("Guard false hits 0")?;
    app.press("Close compare")?;
    app.wait_for("Compare open 0")?;
    // Keep validation errors inside the input, then accept the original
    // name so the test never needs to mutate a file on disk.
    app.press("Rename entry")?;
    app.wait_for("id:tree-edit")?;
    app.clear("id:tree-edit")?;
    app.type_text("id:tree-edit", "../tools")?;
    app.submit("id:tree-edit")?;
    check_blocked(&mut app)?;
    app.clear("id:tree-edit")?;
    app.type_text("id:tree-edit", "tools")?;
    app.submit("id:tree-edit")?;
    app.wait_for_gone("id:tree-edit", Duration::from_secs(1))?;
    check_released(&mut app)
}

#[component]
fn InlineTools() -> impl IntoElement {
    init();
    provide_context(windows::InlineHost);
    view()
        .size_full()
        .relative()
        .flex_col()
        .child(shortcut_probe())
        .child(secondary_button("Guide", welcome::show_learn))
        .child(secondary_button("Diagnostics", welcome::show_diagnostics))
        .child(secondary_button("Packages", store::open_ohpm_window))
        .child(secondary_button("Table", || {
            windows::resources::open_table(None, "string")
        }))
        .child(secondary_button("Wizard", || {
            windows::device::open_local_manager();
            emulator::new_device();
        }))
        .child(secondary_button("Controls", || {
            windows::device::open_local_manager();
            emulator::go(emulator::Page::Controls);
        }))
        .child(welcome::help_window())
        .child(windows::ohpm_window())
        .child(windows::resources::table_window())
        .child(windows::device_window())
}

fn inline() -> Headless {
    let mut config = EngineConfig::new(Root::of::<InlineTools>());
    config.environment.os = nsh_core::platform::Os::Android;
    config.viewport = Size::new(px(1100.), px(820.));
    Headless::start(config).unwrap()
}

#[test]
fn inline_tools_own_shortcuts_until_dismissed() -> Result<(), String> {
    let mut app = inline();
    for trigger in ["Guide", "Diagnostics", "Packages", "Table"] {
        app.wait_for(trigger)?;
        app.press(trigger)?;
        check_blocked(&mut app)?;
        app.press_key("escape")?;
        app.wait_for("Guard false hits 0")?;
    }
    check_released(&mut app)
}

#[test]
fn inline_emulator_dialogs_shield_the_manager_and_dismiss_one_level_at_a_time() -> Result<(), String>
{
    let mut app = inline();
    for (trigger, action) in [
        ("Wizard", "id:emulator.to_images"),
        ("Controls", "id:extended.device"),
    ] {
        app.wait_for(trigger)?;
        app.press(trigger)?;
        app.wait_for(action)?;
        check_blocked(&mut app)?;
        // NSH redirects the press to a button on the controls page or
        // reports the covering wizard heading, which takes no presses.
        assert!(!app.screen().enabled("id:emulator.online")?);
        if let Err(error) = app.press("id:emulator.online") {
            assert!(error.contains("is covered"), "{error}");
        }
        assert!(!app.screen().enabled("id:emulator.online")?);
        assert!(app.screen().selected("id:emulator.local")?);
        app.press_key("escape")?;
        app.wait_for_gone(action, Duration::from_secs(1))?;
        app.wait_for("id:emulator.online")?;
        check_blocked(&mut app)?;
        assert!(app.screen().enabled("id:emulator.online")?);
        app.press("id:emulator.online")?;
        app.wait_for("id:devices.address")?;
        app.press_key("escape")?;
        app.wait_for_gone("id:devices.address", Duration::from_secs(1))?;
    }
    check_released(&mut app)
}
