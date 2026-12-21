use super::*;
use nsh_testing::Headless;
use std::time::Duration;

#[component]
fn TransferWelcome() -> impl IntoElement {
    crate::theme::apply_ide_theme();
    crate::i18n::init_i18n(crate::LanguageOption::En);
    crate::plugins::initialize();
    store::set_welcome_tab(store::WelcomeTab::Customize);
    crate::welcome::welcome_screen()
}

#[test]
fn customize_exports_a_selection_and_cancel_never_writes_the_destination() -> Result<(), String> {
    let mut ui = Headless::start(nsh_engine::EngineConfig {
        viewport: nsh_engine::Size::new(px(1220.), px(1320.)),
        ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<TransferWelcome>())
    })
    .expect("Welcome settings");
    ui.wait_for("id:ide_maintenance.export")?;
    ui.press("id:ide_maintenance.export")?;
    ui.wait_for("id:ide-export-target")?;
    assert!(
        ui.screen()
            .input_text("id:ide-export-target")?
            .is_some_and(|path| path.ends_with("settings.zip"))
    );
    ui.press("Select None")?;
    assert!(!ui.screen().enabled("id:ide-confirm")?);
    ui.press("Invert")?;
    assert!(ui.screen().enabled("id:ide-confirm")?);
    ui.press_key("escape")?;
    ui.wait_for_gone("id:ide-confirm", Duration::from_secs(1))?;
    ui.press("id:ide_maintenance.restore")?;
    ui.wait_for("id:ide-confirm")?;
    ui.press("id:ide-cancel")?;
    ui.wait_for_gone("id:ide-confirm", Duration::from_secs(1))
}

#[test]
fn absent_and_unchecked_groups_never_replace_local_settings() {
    let local = IdePreferences::default();
    let original = PortableIdeSettings::from(&local);
    let mut incoming = original.clone();
    incoming.appearance = None;
    incoming.editor.as_mut().unwrap().font = "Example".into();
    incoming.workspace.as_mut().unwrap().breadcrumb_members = !local.breadcrumb_members;
    let mut plan = Plan {
        action: Action::Import,
        original,
        incoming,
        selected: [false, true, false],
        path: None,
        busy: false,
        error: None,
    };
    assert_eq!(plan.available(), [false, true, true]);
    let mut target = local.clone();
    plan.selected().apply_to(&mut target);
    assert_eq!(target.editor_font, "Example");
    assert_eq!(target.breadcrumb_members, local.breadcrumb_members);
    plan.selected = [false, false, true];
    plan.selected().apply_to(&mut target);
    assert_ne!(target.breadcrumb_members, local.breadcrumb_members);
}
